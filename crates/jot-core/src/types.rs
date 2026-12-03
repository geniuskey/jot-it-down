//! 화면(src/shared/types.ts)과 주고받는 값. JSON 모양을 그쪽 타입과 똑같이 맞춘다.

use serde::{Deserialize, Serialize};

/// 제목·태그를 누가 붙였는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Ai,
    User,
}

impl Source {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ai" => Some(Source::Ai),
            "user" => Some(Source::User),
            _ => None,
        }
    }
}

/// 메모별 AI 처리 상태. off = AI 꺼짐.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoAiState {
    Off,
    Pending,
    Running,
    Done,
    Failed,
}

/// 스티커 메모 색(Windows 스티커 메모와 같은 일곱 가지).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StickyColor {
    #[default]
    Yellow,
    Green,
    Pink,
    Purple,
    Blue,
    Gray,
    Charcoal,
}

impl StickyColor {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "yellow" => StickyColor::Yellow,
            "green" => StickyColor::Green,
            "pink" => StickyColor::Pink,
            "purple" => StickyColor::Purple,
            "blue" => StickyColor::Blue,
            "gray" => StickyColor::Gray,
            "charcoal" => StickyColor::Charcoal,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            StickyColor::Yellow => "yellow",
            StickyColor::Green => "green",
            StickyColor::Pink => "pink",
            StickyColor::Purple => "purple",
            StickyColor::Blue => "blue",
            StickyColor::Gray => "gray",
            StickyColor::Charcoal => "charcoal",
        }
    }
}

/// 메모가 스티커 메모이면 붙는 정보(목록의 색 점, 편집기의 단추).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StickyRef {
    pub color: StickyColor,
    /// 바탕화면에 떠 있는지(닫으면 false, 색과 자리는 남는다).
    pub open: bool,
    pub on_top: bool,
}

/// 스티커 창 하나의 상태. 자리(x, y)는 화면 물리 좌표, 크기(w, h)는 논리 크기. 없으면 앱이 정한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sticky {
    pub memo_id: i64,
    pub color: StickyColor,
    pub open: bool,
    pub on_top: bool,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub w: Option<i64>,
    pub h: Option<i64>,
    /// 창 제목에 쓸 글(메모 제목 또는 첫 줄).
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TagRef {
    pub id: i64,
    pub name: String,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoSummary {
    pub id: i64,
    /// AI가 붙였거나 사용자가 직접 적은 제목. 없으면 null(화면은 첫 줄을 쓴다).
    pub title: Option<String>,
    pub title_source: Option<Source>,
    /// 본문 앞부분(공백 정리).
    pub preview: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub tags: Vec<TagRef>,
    pub ai: MemoAiState,
    pub related_count: i64,
    pub sticky: Option<StickyRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Memo {
    pub id: i64,
    pub title: Option<String>,
    pub title_source: Option<Source>,
    pub preview: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub tags: Vec<TagRef>,
    pub ai: MemoAiState,
    pub related_count: i64,
    pub sticky: Option<StickyRef>,
    pub body: String,
    pub revision: i64,
}

impl Memo {
    pub fn new(s: MemoSummary, body: String, revision: i64) -> Self {
        Memo {
            id: s.id,
            title: s.title,
            title_source: s.title_source,
            preview: s.preview,
            created_at: s.created_at,
            updated_at: s.updated_at,
            tags: s.tags,
            ai: s.ai,
            related_count: s.related_count,
            sticky: s.sticky,
            body,
            revision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedMemo {
    pub id: i64,
    pub title: Option<String>,
    pub preview: String,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoDetail {
    pub memo: Memo,
    pub related: Vec<RelatedMemo>,
    pub ai_error: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// 검색 결과 조각. h = 일치 부분, br = 줄바꿈 표시.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub t: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub h: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub br: bool,
}

impl Segment {
    pub fn text(t: impl Into<String>) -> Self {
        Segment { t: t.into(), h: false, br: false }
    }
    pub fn hit(t: impl Into<String>) -> Self {
        Segment { t: t.into(), h: true, br: false }
    }
    pub fn br() -> Self {
        Segment { t: "\n".into(), h: false, br: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub id: i64,
    pub title: Option<String>,
    pub first_line: String,
    pub segments: Vec<Segment>,
    pub match_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub tags: Vec<TagRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub body: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TagInfo {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    pub enabled: bool,
    pub base_url: String,
    pub chat_model: String,
    /// 비우면 임베딩 없이 글자 겹침으로만 후보를 고른다.
    pub embed_model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shortcuts {
    pub capture: String,
    pub search: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub shortcuts: Shortcuts,
    pub launch_at_login: bool,
    pub ai: AiSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AiConnState {
    Off,
    Idle,
    Working,
    Offline,
    NeedsSetup,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    pub enabled: bool,
    pub state: AiConnState,
    pub pending: i64,
    pub failed: i64,
    pub running: Option<i64>,
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub next_retry_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModel {
    pub name: String,
    pub size_gb: f64,
    pub embedding: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiTestResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub models: Vec<OllamaModel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub data_dir: String,
    pub db_path: String,
    pub memo_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportResult {
    pub path: String,
    pub count: i64,
}

/// core 가 화면에 알리는 일.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CoreEvent {
    MemosChanged {
        #[serde(skip_serializing_if = "Option::is_none")]
        ids: Option<Vec<i64>>,
    },
    DraftsChanged,
    AiStatus {
        status: AiStatus,
    },
    MemoAiUpdated {
        id: i64,
    },
    SettingsChanged {
        settings: Settings,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn event_json_matches_the_renderer_types() {
        let e = CoreEvent::MemosChanged { ids: Some(vec![1]) };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({"type": "memos-changed", "ids": [1]}));
        let e = CoreEvent::MemosChanged { ids: None };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({"type": "memos-changed"}));
        let e = CoreEvent::DraftsChanged;
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({"type": "drafts-changed"}));
        let e = CoreEvent::MemoAiUpdated { id: 3 };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({"type": "memo-ai-updated", "id": 3}));
        assert_eq!(serde_json::to_value(AiConnState::NeedsSetup).unwrap(), json!("needs-setup"));
        assert_eq!(
            serde_json::to_value(Segment::text("a")).unwrap(),
            json!({"t": "a"}),
        );
        assert_eq!(serde_json::to_value(Segment::hit("a")).unwrap(), json!({"t": "a", "h": true}));
    }
}
