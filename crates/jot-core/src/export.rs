use crate::errors::Result;
use crate::text::{collapse_space, date_local, first_line, iso_local, js_trim, truncate_cp};
use crate::types::{ExportResult, Memo, TagRef};
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

fn heading(memo: &Memo) -> String {
    let base = memo.title.clone().unwrap_or_else(|| first_line(&memo.body));
    let h = truncate_cp(js_trim(&collapse_space(&base, " ")), 80, "…");
    if h.is_empty() { format!("메모 {}", memo.id) } else { h }
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s{0,3}(`{3,}|~{3,})").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^( {0,3})(#{1,6})(?:[ \t]|$)").unwrap());

/// 파일 하나로 모을 때 메모 안의 제목(#)을 두 단계 낮춘다: 메모마다 `##` 제목 아래에 들어가도록.
/// 코드 울타리(``` ~~~) 안은 건드리지 않는다. 6단계를 넘으면 6단계로 둔다.
pub fn demote_headings(body: &str, by: usize) -> String {
    let mut fence: Option<String> = None;
    body.split('\n')
        .map(|line| {
            if let Some(f) = FENCE.captures(line) {
                let mark = f.get(1).unwrap().as_str();
                match &fence {
                    None => fence = Some(mark.to_string()),
                    Some(open) => {
                        let rest = js_trim(line);
                        let after = rest.get(mark.len()..).unwrap_or("");
                        if mark.as_bytes()[0] == open.as_bytes()[0] && mark.len() >= open.len() && js_trim(after).is_empty() {
                            fence = None;
                        }
                    }
                }
                return line.to_string();
            }
            if fence.is_some() {
                return line.to_string();
            }
            let Some(h) = HEADING.captures(line) else { return line.to_string() };
            let indent = h.get(1).unwrap().as_str();
            let hashes = h.get(2).unwrap().as_str();
            let level = (hashes.len() + by).min(6);
            format!("{indent}{}{}", "#".repeat(level), &line[indent.len() + hashes.len()..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Obsidian 등에서 쓰는 태그 이름: 공백은 _ 로.
fn tag_word(name: &str) -> String {
    collapse_space(name, "_")
}

/// 모든 메모를 Markdown 파일 하나로. 메모마다 시각과 태그를 적고, 본문 안 제목만 두 단계 낮춘다.
pub fn render_single(rows: &[Memo], exported_at: i64) -> String {
    let mut out: Vec<String> = vec![
        "# 일단적어 메모 내보내기".into(),
        String::new(),
        format!("- 내보낸 시각: {}", iso_local(exported_at)),
        format!("- 메모 수: {}", rows.len()),
        String::new(),
    ];
    for memo in rows {
        out.push("---".into());
        out.push(String::new());
        out.push(format!("## {}", heading(memo)));
        out.push(String::new());
        out.push(format!("- 번호: {}", memo.id));
        out.push(format!("- 작성: {}", iso_local(memo.created_at)));
        out.push(format!("- 수정: {}", iso_local(memo.updated_at)));
        let tags = if memo.tags.is_empty() {
            "(없음)".to_string()
        } else {
            memo.tags.iter().map(|t| format!("#{}", tag_word(&t.name))).collect::<Vec<_>>().join(" ")
        };
        out.push(format!("- 태그: {tags}"));
        out.push(String::new());
        out.push(demote_headings(&memo.body, 2));
        out.push(String::new());
    }
    out.join("\n")
}

fn yaml_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// 메모 하나를 front matter 가 있는 Markdown 으로(Obsidian 등에서 바로 읽힘). 본문은 적은 그대로.
pub fn render_memo_file(memo: &Memo, tags: &[TagRef]) -> String {
    let mut fm: Vec<String> = vec!["---".into(), format!("id: {}", memo.id)];
    if let Some(title) = memo.title.as_deref().filter(|t| !t.is_empty()) {
        fm.push(format!("title: {}", yaml_string(title)));
    }
    fm.push(format!("created: {}", iso_local(memo.created_at)));
    fm.push(format!("updated: {}", iso_local(memo.updated_at)));
    fm.push(format!("tags: [{}]", tags.iter().map(|t| yaml_string(&tag_word(&t.name))).collect::<Vec<_>>().join(", ")));
    fm.push("---".into());
    fm.push(String::new());
    format!("{}{}\n", fm.join("\n"), memo.body)
}

static RESERVED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(con|prn|aux|nul|com\d|lpt\d)$").unwrap());

/// Windows 에서 쓸 수 있는 파일 이름.
pub fn safe_file_name(s: &str, max: usize) -> String {
    let replaced: String =
        s.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20 { ' ' } else { c }).collect();
    let name = js_trim(&collapse_space(&replaced, " ")).to_string();
    let name = truncate_cp(&name, max, "");
    let name = name.trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() || RESERVED.is_match(&name) { format!("_{name}") } else { name }
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn export_markdown(rows: &[Memo], folder: bool, target: &Path, now: i64) -> Result<ExportResult> {
    let path = target.to_string_lossy().into_owned();
    if !folder {
        write_atomic(target, &render_single(rows, now))?;
        return Ok(ExportResult { path, count: rows.len() as i64 });
    }
    fs::create_dir_all(target)?;
    let mut used: HashSet<String> = HashSet::new();
    for memo in rows {
        let base = format!("{} {:04} {}", date_local(memo.created_at), memo.id, safe_file_name(&heading(memo), 50));
        let mut name = format!("{base}.md");
        let mut i = 2;
        while used.contains(&name.to_lowercase()) {
            name = format!("{base} ({i}).md");
            i += 1;
        }
        used.insert(name.to_lowercase());
        write_atomic(&target.join(&name), &render_memo_file(memo, &memo.tags))?;
    }
    Ok(ExportResult { path, count: rows.len() as i64 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{MemoAiState, Source};

    fn memo(body: &str) -> Memo {
        Memo {
            id: 7,
            title: None,
            title_source: None,
            preview: String::new(),
            created_at: 1_764_738_000_000,
            updated_at: 1_764_741_600_000,
            tags: vec![TagRef { id: 1, name: "회의 메모".into(), source: Source::Ai }],
            ai: MemoAiState::Off,
            related_count: 0,
            sticky: None,
            body: body.into(),
            revision: 1,
        }
    }

    #[test]
    fn demotes_headings_outside_code() {
        let body = "# 큰 제목\n본문\n```sh\n# 주석은 그대로\n```\n###### 여섯";
        assert_eq!(demote_headings(body, 2), "### 큰 제목\n본문\n```sh\n# 주석은 그대로\n```\n###### 여섯");
        let m = memo(body);
        let md = render_single(std::slice::from_ref(&m), m.updated_at);
        assert!(md.contains("## 큰 제목\n"));
        assert!(md.contains("### 큰 제목\n본문"));
        assert!(md.contains("- 태그: #회의_메모"));
        assert!(render_single(&[], 0).contains("- 메모 수: 0"));
    }

    #[test]
    fn memo_file_keeps_body() {
        let m = memo("# 큰 제목\n본문");
        let file = render_memo_file(&m, &m.tags);
        assert!(file.contains("tags: [\"회의_메모\"]"));
        assert!(file.ends_with("# 큰 제목\n본문\n"));
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("a<b>c:d\"e/f\\g|h?i*j", 60), "a b c d e f g h i j");
        assert_eq!(safe_file_name("CON", 60), "_CON");
        assert_eq!(safe_file_name("끝에 점...", 60), "끝에 점");
    }
}
