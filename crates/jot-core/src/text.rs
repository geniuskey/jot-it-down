//! 본문 정리, 검색어 나누기, 일치 위치, 검색 결과 조각, 날짜 표기.
//!
//! 위치는 모두 글자(char) 단위다. 같은 일을 하던 TypeScript 판은 UTF-16 단위였으므로,
//! 이모지처럼 BMP 밖의 글자가 있을 때만 조각을 자르는 길이가 한 글자씩 다를 수 있다.

use crate::plain::{first_plain_line, plain_preview};
use crate::types::Segment;
use chrono::{Local, TimeZone};
use unicode_normalization::UnicodeNormalization;

/// JavaScript 정규식의 `\s`(u 플래그)와 같은 공백.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}'
            | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

pub fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// JavaScript `String.prototype.trim` 과 같은 공백 걷기.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// 이어진 공백(`\s+`)을 하나로 바꾼다.
pub fn collapse_space(s: &str, with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_js_space(c) {
            if !in_space {
                out.push_str(with);
                in_space = true;
            }
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// 저장 전 본문 정리: 줄바꿈을 LF로, 앞쪽 빈 줄과 끝 공백만 걷어 낸다. 내용은 그대로 둔다.
pub fn normalize_body(raw: &str) -> String {
    let s = nfc(raw).replace("\r\n", "\n").replace('\r', "\n");
    // 앞쪽에서 공백(스페이스·탭·전각 공백)만 있는 줄을 뗀다.
    let mut start = 0;
    loop {
        let rest = &s[start..];
        let skipped = rest.trim_start_matches([' ', '\t', '\u{3000}']);
        if let Some(after) = skipped.strip_prefix('\n') {
            start = s.len() - after.len();
        } else {
            break;
        }
    }
    s[start..].trim_end_matches(is_js_space).to_string()
}

pub fn is_blank(s: &str) -> bool {
    s.chars()
        .all(|c| is_js_space(c) || matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}'))
}

/// 대소문자 구분 없는 비교용 접기.
pub fn fold(s: &str) -> String {
    s.to_lowercase()
}

pub fn cp_len(s: &str) -> usize {
    s.chars().count()
}

pub fn truncate_cp(s: &str, max: usize, ellipsis: &str) -> String {
    match s.char_indices().nth(max) {
        None => s.to_string(),
        Some((i, _)) => format!("{}{}", &s[..i], ellipsis),
    }
}

/// 공백으로 나눈 검색어. 각 조각은 글자 그대로 일치해야 한다(AND).
pub fn split_terms(query: &str) -> Vec<String> {
    let q = nfc(query);
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for t in q.split(is_js_space) {
        if t.is_empty() {
            continue;
        }
        if !seen.insert(fold(t)) {
            continue;
        }
        out.push(t.to_string());
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 원문 기준 [시작, 끝) 글자 위치.
pub type Range = (usize, usize);

/// 본문에서 검색어가 나타나는 모든 범위(원문 기준, 겹치면 합침).
pub fn find_ranges(body: &str, terms: &[String]) -> Vec<Range> {
    if terms.is_empty() {
        return vec![];
    }
    // 글자마다 접은 결과와, 접은 글자가 원문 몇 번째 글자에서 왔는지.
    let mut folded: Vec<char> = Vec::new();
    let mut origin: Vec<usize> = Vec::new();
    for (i, ch) in body.chars().enumerate() {
        for f in ch.to_lowercase() {
            folded.push(f);
            origin.push(i);
        }
    }
    let mut ranges: Vec<Range> = Vec::new();
    for term in terms {
        let ft: Vec<char> = fold(term).chars().collect();
        if ft.is_empty() {
            continue;
        }
        let mut from = 0;
        while let Some(idx) = find_chars(&folded, &ft, from) {
            ranges.push((origin[idx], origin[idx + ft.len() - 1] + 1));
            from = idx + ft.len();
        }
    }
    ranges.sort();
    let mut merged: Vec<Range> = Vec::new();
    for r in ranges {
        match merged.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => merged.push(r),
        }
    }
    merged
}

fn find_chars(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

pub fn contains_all(body: &str, terms: &[String]) -> bool {
    let f = fold(body);
    terms.iter().all(|t| f.contains(&fold(t)))
}

fn push_text(out: &mut Vec<Segment>, text: &[char], hit: bool) {
    if text.is_empty() {
        return;
    }
    let s: String = text.iter().collect();
    if hit {
        out.push(Segment::hit(collapse_newlines(&s, " ")));
        return;
    }
    for (i, p) in split_newline_runs(&s).into_iter().enumerate() {
        if i > 0 && out.last().is_some_and(|last| !last.br) {
            out.push(Segment::br());
        }
        if !p.is_empty() {
            out.push(Segment::text(p));
        }
    }
}

/// JavaScript `s.split(/\n+/)`: 이어진 줄바꿈을 한 구분자로 본다.
fn split_newline_runs(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut prev_nl = false;
    for c in s.chars() {
        if c == '\n' {
            if !prev_nl {
                parts.push(std::mem::take(&mut cur));
            }
            prev_nl = true;
        } else {
            cur.push(c);
            prev_nl = false;
        }
    }
    parts.push(cur);
    parts
}

fn collapse_newlines(s: &str, with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_nl = false;
    for c in s.chars() {
        if c == '\n' {
            if !prev_nl {
                out.push_str(with);
            }
            prev_nl = true;
        } else {
            out.push(c);
            prev_nl = false;
        }
    }
    out
}

/// 첫 일치 위치 주변 문장을 잘라 강조 조각으로 만든다. 일치가 없으면 본문 앞부분을 돌려준다.
pub fn build_snippet(body: &str, ranges: &[Range]) -> Vec<Segment> {
    build_snippet_with(body, ranges, 36, 160)
}

pub fn build_snippet_with(body: &str, ranges: &[Range], before: usize, max: usize) -> Vec<Segment> {
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut out: Vec<Segment> = Vec::new();
    let Some(&first) = ranges.first() else {
        let end = len.min(max);
        push_text(&mut out, &chars[..end], false);
        if end < len {
            out.push(Segment::text("…"));
        }
        return out;
    };
    let mut start = first.0.saturating_sub(before);
    let nl = chars[..first.0].iter().rposition(|&c| c == '\n');
    match nl {
        Some(nl) if nl >= start => start = nl + 1,
        _ if start > 0 => {
            if let Some(sp) = chars[start..first.0].iter().position(|&c| is_js_space(c))
                && sp < 10
            {
                start += sp + 1;
            }
        }
        _ => {}
    }
    let end = first.1.max(len.min(start + max));

    if start > 0 {
        out.push(Segment::text("…"));
    }
    let mut pos = start;
    for &(rs, re) in ranges {
        if re <= start {
            continue;
        }
        if rs >= end {
            break;
        }
        let s = rs.max(start);
        let e = re.min(end);
        push_text(&mut out, &chars[pos..s], false);
        push_text(&mut out, &chars[s..e], true);
        pos = e;
    }
    push_text(&mut out, &chars[pos..end], false);
    if end < len {
        out.push(Segment::text("…"));
    }
    // 앞뒤 줄바꿈 표시는 의미가 없으니 뺀다.
    while out.last().is_some_and(|s| s.br) {
        out.pop();
    }
    if let Some(first_real) = out.iter().position(|s| !s.br && s.t != "…")
        && first_real > 0
    {
        let mut i = first_real;
        while i > 0 {
            i -= 1;
            if out[i].br {
                out.remove(i);
            }
        }
    }
    out
}

/// 목록 미리보기: Markdown 표시를 걷어 낸 한 줄.
pub fn preview(body: &str, max: usize) -> String {
    plain_preview(body, max)
}

/// 제목 대신 쓰는 첫 줄: Markdown 표시(# - [ ] > 등)를 걷어 낸다.
pub fn first_line(body: &str) -> String {
    first_plain_line(body, 80, "…")
}

/// 한 줄로 만들고 길이를 자른다.
pub fn one_line(s: &str, max: usize) -> String {
    truncate_cp(js_trim(&collapse_space(s, " ")), max, "…")
}

/// 화면에 보일 태그 이름. 비면 None.
pub fn clean_tag_name(raw: &str) -> Option<String> {
    let s = nfc(raw);
    let s = s.trim_start_matches(|c: char| c == '#' || c == '＃' || is_js_space(c));
    let s = collapse_space(s, " ");
    let s = js_trim(&s);
    let s = s.trim_end_matches([',', '，', ';', '；', '.', '。']);
    let s = js_trim(s);
    if s.is_empty() {
        return None;
    }
    Some(truncate_cp(s, 30, ""))
}

/// 같은 태그인지 가리는 키: 대소문자·공백·구분 기호를 무시한다.
pub fn tag_norm(name: &str) -> String {
    nfc(name)
        .to_lowercase()
        .chars()
        .filter(|&c| !(is_js_space(c) || matches!(c, '_' | '-' | '·' | '.')))
        .collect()
}

fn local(ms: i64) -> chrono::DateTime<Local> {
    Local.timestamp_millis_opt(ms).single().unwrap_or_else(|| Local.timestamp_millis_opt(0).unwrap())
}

/// 로컬 시간대 ISO 8601 (예: 2026-12-03T14:22:05+09:00)
pub fn iso_local(ms: i64) -> String {
    local(ms).format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

pub fn date_local(ms: i64) -> String {
    local(ms).format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(q: &str) -> Vec<String> {
        split_terms(q)
    }

    #[test]
    fn normalizes_body() {
        assert_eq!(normalize_body("첫 문단 첫 줄\r\n둘째 줄\r\n\r\n  들여쓴 둘째 문단\n"), "첫 문단 첫 줄\n둘째 줄\n\n  들여쓴 둘째 문단");
        assert_eq!(normalize_body("  \n\t\n  본문 \n"), "  본문");
        assert!(is_blank("　 \n"));
        assert!(is_blank("\u{200B}\n"));
        assert!(!is_blank("a"));
    }

    #[test]
    fn finds_and_merges_ranges() {
        assert_eq!(find_ranges("반도체열화상카메라", &terms("화상카")), vec![(4, 7)]);
        assert_eq!(find_ranges("FLIR Thermal Camera", &terms("thermal CAM")), vec![(5, 12), (13, 16)]);
        assert_eq!(find_ranges("aaaa", &terms("aa a")), vec![(0, 4)]);
    }

    #[test]
    fn snippet_splits_lines_and_marks_hits() {
        let s = build_snippet("첫 줄\n\n둘째 화상카 줄", &find_ranges("첫 줄\n\n둘째 화상카 줄", &terms("화상카")));
        assert_eq!(s, vec![Segment::text("…"), Segment::text("둘째 "), Segment::hit("화상카"), Segment::text(" 줄")]);
        let s = build_snippet("하나\n\n둘", &[]);
        assert_eq!(s, vec![Segment::text("하나"), Segment::br(), Segment::text("둘")]);
    }

    #[test]
    fn tag_names() {
        assert_eq!(clean_tag_name(" #좌석   배치, ").as_deref(), Some("좌석 배치"));
        assert_eq!(clean_tag_name("##"), None);
        assert_eq!(tag_norm("좌석 배치"), tag_norm("좌석배치"));
        assert_eq!(tag_norm("A_b-c·d.e"), "abcde");
    }

    #[test]
    fn one_line_and_truncate() {
        assert_eq!(one_line("  내 제목\n ", 80), "내 제목");
        assert_eq!(truncate_cp("가나다라", 2, "…"), "가나…");
        assert_eq!(truncate_cp("가나", 2, "…"), "가나");
    }
}
