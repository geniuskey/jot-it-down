//! Markdown 으로 쓴 본문에서 목록·제목·파일 이름에 보일 맨글을 뽑는다(src/shared/plain.ts 와 같은 규칙).
//! 본문 자체는 바꾸지 않는다(검색·강조는 원문 그대로를 쓴다).

use crate::text::{collapse_space, is_js_space, js_trim, truncate_cp};
use regex::Regex;
use std::sync::LazyLock;

static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").unwrap());
static STRIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"~~(.+?)~~").unwrap());
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!?\[([^\]\n]*)\]\([^)\n]*\)").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{1,6}[ \t]+").unwrap());
static TASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[[ xX]\][ \t]+").unwrap());
/// 번호 목록 표시 뒤에 또 '12. ' 같은 숫자가 오는지(날짜 '2026. 12. 3.' 를 목록으로 보지 않기 위해).
static NUMBER_AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[ \t]+\d+[.)](?:[ \t]|$)").unwrap());

/// 줄머리의 목록 표시(-·*·+ 또는 1~3자리 번호)와 그 뒤 공백의 길이(바이트). 없으면 None.
fn list_marker_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let marker = match bytes.first()? {
        b'-' | b'*' | b'+' => 1,
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits > 3 || !matches!(bytes.get(digits), Some(b'.' | b')')) {
                return None;
            }
            if NUMBER_AFTER.is_match(&s[digits + 1..]) {
                return None;
            }
            digits + 1
        }
        _ => return None,
    };
    let spaces = s[marker..].bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
    (spaces > 0).then_some(marker + spaces)
}

/// 한 줄에서 줄머리 표시(인용 >, 제목 #, 목록 -·1., 할 일 [ ])와 흔한 꾸밈(**, ~~, `, 링크)을 걷어 낸다.
pub fn plain_line(line: &str) -> String {
    let mut s = js_trim(line);
    // 인용 표시: (>[ \t]?)+
    while let Some(rest) = s.strip_prefix('>') {
        s = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
    }
    if let Some(m) = HEADING.find(s) {
        s = &s[m.end()..];
    }
    if let Some(n) = list_marker_len(s) {
        s = &s[n..];
    }
    if let Some(m) = TASK.find(s) {
        s = &s[m.end()..];
    }
    let s = BOLD.replace_all(s, "${1}");
    let s = STRIKE.replace_all(&s, "${1}");
    let s = CODE.replace_all(&s, "${1}");
    let s = LINK.replace_all(&s, "${1}");
    js_trim(&collapse_space(&s, " ")).to_string()
}

/// 줄머리 공백(`\s{0,3}`)을 건너뛴 나머지. 공백이 4개 이상이면 None.
fn after_indent(line: &str) -> Option<&str> {
    let mut rest = line;
    for _ in 0..3 {
        match rest.chars().next() {
            Some(c) if is_js_space(c) => rest = &rest[c.len_utf8()..],
            _ => break,
        }
    }
    Some(rest)
}

/// 코드 울타리(```)나 가로줄(---)처럼 글이 없는 줄인지.
fn is_decor(line: &str) -> bool {
    let Some(rest) = after_indent(line) else { return false };
    if rest.starts_with("```") || rest.starts_with("~~~") {
        return true;
    }
    // 가로줄: 같은 기호(-·*·_)가 세 번 이상, 사이에는 스페이스·탭만.
    let Some(mark) = rest.chars().next().filter(|c| matches!(c, '-' | '*' | '_')) else {
        return false;
    };
    let mut count = 0;
    for c in rest.chars() {
        if c == mark {
            count += 1;
        } else if c != ' ' && c != '\t' {
            return false;
        }
    }
    count >= 3
}

/// 글이 있는 첫 줄의 맨글(제목이 없을 때 제목 대신 쓴다).
pub fn first_plain_line(body: &str, max: usize, ellipsis: &str) -> String {
    for line in body.split('\n') {
        if is_decor(line) {
            continue;
        }
        let p = plain_line(line);
        if !p.is_empty() {
            return truncate_cp(&p, max, ellipsis);
        }
    }
    String::new()
}

/// 본문 전체를 한 줄 맨글로(목록 미리보기).
pub fn plain_preview(body: &str, max: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut len = 0;
    for line in body.split('\n') {
        if is_decor(line) {
            continue;
        }
        let p = plain_line(line);
        if p.is_empty() {
            continue;
        }
        len += p.chars().count() + 1;
        parts.push(p);
        if len > max * 2 {
            break;
        }
    }
    truncate_cp(&parts.join(" "), max, "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(body: &str) -> String {
        first_plain_line(body, 80, "…")
    }

    #[test]
    fn first_line_drops_markdown_marks() {
        assert_eq!(first("# 회의록\n본문"), "회의록");
        assert_eq!(first("```\ncode\n```"), "code");
        assert_eq!(first("---\n- [ ] **우유** 사기"), "우유 사기");
        assert_eq!(first("> [링크 글](https://x.test) 참고"), "링크 글 참고");
        assert_eq!(first("#2F4BD1 계열로 통일"), "#2F4BD1 계열로 통일");
        assert_eq!(first("2026. 12. 3. 회의"), "2026. 12. 3. 회의");
        assert_eq!(first("12. 3. 할 일"), "12. 3. 할 일");
        assert_eq!(first("1. 하나"), "하나");
        assert_eq!(first("1)  둘"), "둘");
        assert_eq!(first("-> 화살표"), "-> 화살표");
        assert_eq!(first(">> 겹 인용"), "겹 인용");
        assert_eq!(first("* * *\n남은 글"), "남은 글");
        assert_eq!(first("    ---\n남은 글"), "---");
    }

    #[test]
    fn preview_joins_lines() {
        assert_eq!(plain_preview("# 장보기\n\n- [ ] 우유\n- [x] `빵`", 140), "장보기 우유 빵");
        assert_eq!(plain_preview("가나다라마", 3), "가나다…");
    }
}
