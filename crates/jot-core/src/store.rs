use crate::db::Db;
use crate::errors::{Result, RpcError};
use crate::settings::{apply_patch, merge_settings};
use crate::text::{
    build_snippet, clean_tag_name, contains_all, cp_len, find_ranges, first_line, fold, is_blank, normalize_body,
    one_line, preview, split_terms, tag_norm,
};
use crate::plain::first_plain_line;
use crate::types::{
    Draft, Memo, MemoAiState, MemoDetail, MemoSummary, RelatedMemo, SearchHit, Settings, Source, Sticky, StickyColor,
    StickyRef, TagInfo, TagRef,
};
use crate::Clock;
use regex::Regex;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Row};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Job {
    pub memo_id: i64,
    pub revision: i64,
    pub attempts: i64,
}

#[derive(Debug, Clone)]
pub struct AnalysisResult {
    pub revision: i64,
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub related: Vec<(i64, String)>,
    pub embedding: Option<(String, Vec<f32>)>,
}

#[derive(Debug, Clone)]
pub struct CorpusMemo {
    pub id: i64,
    pub body: String,
    pub title: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Applied,
    Stale,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobCounts {
    pub pending: i64,
    pub failed: i64,
    pub running: i64,
}

struct MemoRow {
    id: i64,
    body: String,
    title: Option<String>,
    title_source: Option<Source>,
    revision: i64,
    created_at: i64,
    updated_at: i64,
    job_status: Option<String>,
    related_count: i64,
    sticky: Option<StickyRef>,
}

const MEMO_SELECT: &str = "
  SELECT m.id, m.body, m.title, m.title_source, m.revision, m.created_at, m.updated_at, m.deleted_at,
         j.status AS job_status,
         (SELECT count(*) FROM memo_links l JOIN memos o ON o.id = l.b WHERE l.a = m.id AND o.deleted_at IS NULL)
       + (SELECT count(*) FROM memo_links l JOIN memos o ON o.id = l.a WHERE l.b = m.id AND o.deleted_at IS NULL)
           AS related_count,
         s.color AS sticky_color, s.open AS sticky_open, s.on_top AS sticky_on_top
    FROM memos m LEFT JOIN ai_jobs j ON j.memo_id = m.id LEFT JOIN stickies s ON s.memo_id = m.id";

fn memo_row(r: &Row<'_>) -> rusqlite::Result<MemoRow> {
    let ts: Option<String> = r.get("title_source")?;
    let color: Option<String> = r.get("sticky_color")?;
    let sticky = match color {
        Some(c) => Some(StickyRef {
            color: StickyColor::parse(&c).unwrap_or_default(),
            open: r.get::<_, i64>("sticky_open")? != 0,
            on_top: r.get::<_, i64>("sticky_on_top")? != 0,
        }),
        None => None,
    };
    Ok(MemoRow {
        id: r.get("id")?,
        body: r.get("body")?,
        title: r.get("title")?,
        title_source: ts.as_deref().and_then(Source::parse),
        revision: r.get("revision")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        job_status: r.get("job_status")?,
        related_count: r.get("related_count")?,
        sticky,
    })
}

const STICKY_SELECT: &str = "
  SELECT s.memo_id, s.color, s.open, s.on_top, s.x, s.y, s.w, s.h, m.title, m.body
    FROM stickies s JOIN memos m ON m.id = s.memo_id";

fn sticky_row(r: &Row<'_>) -> rusqlite::Result<Sticky> {
    let color: String = r.get(1)?;
    let title: Option<String> = r.get(8)?;
    let body: String = r.get(9)?;
    Ok(Sticky {
        memo_id: r.get(0)?,
        color: StickyColor::parse(&color).unwrap_or_default(),
        open: r.get::<_, i64>(2)? != 0,
        on_top: r.get::<_, i64>(3)? != 0,
        x: r.get(4)?,
        y: r.get(5)?,
        w: r.get(6)?,
        h: r.get(7)?,
        title: title.filter(|t| !t.is_empty()).unwrap_or_else(|| first_plain_line(&body, 60, "…")),
    })
}

/// 스티커에서 바꿀 것만 담는다(None = 그대로).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StickyPatch {
    pub color: Option<StickyColor>,
    pub open: Option<bool>,
    pub on_top: Option<bool>,
    /// 자리와 크기는 함께 바꾼다: (x, y, w, h)
    pub bounds: Option<(i64, i64, i64, i64)>,
}

impl StickyPatch {
    /// 목록에 보이는 것(색·열림·항상 위)이 바뀌는지. 자리만 바뀌면 화면들에 알리지 않는다.
    pub fn visible(&self) -> bool {
        self.color.is_some() || self.open.is_some() || self.on_top.is_some()
    }
}

fn draft_row(r: &Row<'_>) -> rusqlite::Result<Draft> {
    Ok(Draft { id: r.get(0)?, body: r.get(1)?, created_at: r.get(2)?, updated_at: r.get(3)? })
}

static DRAFT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,64}$").unwrap());

pub struct Store {
    db: Option<Db>,
    now: Clock,
    /// 목록에 AI 상태를 보일지(설정이 바뀌면 Core 가 고친다).
    pub ai_enabled: bool,
    /// 편집 뒤 AI가 다시 분석하기까지 기다리는 시간(연속 입력 중 재분석 방지).
    edit_settle_ms: i64,
}

fn not_found() -> RpcError {
    RpcError::not_found("메모를 찾을 수 없습니다.")
}

impl Store {
    pub fn new(db: Db, now: Clock, edit_settle_ms: i64) -> Self {
        Store { db: Some(db), now, ai_enabled: false, edit_settle_ms }
    }

    fn db(&self) -> Result<&Db> {
        self.db.as_ref().ok_or_else(|| RpcError::internal("데이터베이스가 닫혔습니다."))
    }

    fn now(&self) -> i64 {
        (self.now)()
    }

    pub fn close(&mut self) -> Result<()> {
        match self.db.take() {
            Some(db) => db.close(),
            None => Ok(()),
        }
    }

    // ───────────────────────── 메모 ─────────────────────────

    pub fn create_memo(&self, raw_body: &str, draft_id: Option<&str>) -> Result<Memo> {
        let body = normalize_body(raw_body);
        if is_blank(&body) {
            return Err(RpcError::empty("빈 메모는 저장하지 않습니다."));
        }
        let now = self.now();
        let db = self.db()?;
        let id = db.tx(|| {
            db.run("INSERT INTO memos (body, created_at, updated_at) VALUES (?, ?, ?)", params![body, now, now])?;
            let id = db.last_insert_rowid();
            self.enqueue(id, 1, now)?;
            if let Some(d) = draft_id {
                db.run("DELETE FROM drafts WHERE id = ?", [d])?;
            }
            Ok(id)
        })?;
        self.get_memo(id)?.ok_or_else(not_found)
    }

    pub fn update_memo(&self, id: i64, raw_body: &str) -> Result<Memo> {
        let body = normalize_body(raw_body);
        if is_blank(&body) {
            return Err(RpcError::empty("본문이 비면 저장하지 않습니다. 메모를 지우려면 삭제를 쓰세요."));
        }
        let now = self.now();
        let db = self.db()?;
        db.tx(|| {
            let row = db.get("SELECT revision, body, deleted_at FROM memos WHERE id = ?", [id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?))
            })?;
            let Some((revision, old_body, deleted_at)) = row else { return Err(not_found()) };
            if deleted_at.is_some() {
                return Err(not_found());
            }
            if old_body == body {
                return Ok(());
            }
            let revision = revision + 1;
            db.run("UPDATE memos SET body = ?, revision = ?, updated_at = ? WHERE id = ?", params![body, revision, now, id])?;
            self.enqueue(id, revision, now + self.edit_settle_ms)
        })?;
        self.get_memo(id)?.ok_or_else(not_found)
    }

    /// 지운 메모는 목록·검색·추천에서 바로 빠지고, 다음 실행 때 완전히 삭제된다.
    pub fn delete_memo(&self, id: i64) -> Result<()> {
        let db = self.db()?;
        let changes = db.run("UPDATE memos SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL", params![self.now(), id])?;
        if changes == 0 && !db.exists("SELECT 1 FROM memos WHERE id = ?", [id])? {
            return Err(not_found());
        }
        Ok(())
    }

    pub fn restore_memo(&self, id: i64) -> Result<()> {
        let changes = self.db()?.run("UPDATE memos SET deleted_at = NULL WHERE id = ?", [id])?;
        if changes == 0 {
            return Err(RpcError::not_found("되돌릴 메모가 없습니다. 이미 완전히 삭제되었습니다."));
        }
        Ok(())
    }

    pub fn purge_deleted(&self) -> Result<usize> {
        let db = self.db()?;
        db.tx(|| {
            let n = db.run("DELETE FROM memos WHERE deleted_at IS NOT NULL", [])?;
            self.drop_orphan_tags()?;
            Ok(n)
        })
    }

    pub fn get_memo(&self, id: i64) -> Result<Option<Memo>> {
        let sql = format!("{MEMO_SELECT} WHERE m.id = ? AND m.deleted_at IS NULL");
        let Some(row) = self.db()?.get(&sql, [id], memo_row)? else { return Ok(None) };
        let tags = self.tags_for(&[row.id])?.remove(&row.id).unwrap_or_default();
        Ok(Some(self.memo(row, tags)))
    }

    pub fn get_detail(&self, id: i64) -> Result<Option<MemoDetail>> {
        let Some(memo) = self.get_memo(id)? else { return Ok(None) };
        let db = self.db()?;
        let related = db.all(
            "SELECT o.id, o.title, o.body, o.created_at, l.reason
               FROM memo_links l
               JOIN memos o ON o.id = (CASE WHEN l.a = ?1 THEN l.b ELSE l.a END)
              WHERE (l.a = ?1 OR l.b = ?1) AND o.deleted_at IS NULL
              ORDER BY l.created_at DESC
              LIMIT 12",
            [id],
            |r| {
                let body: String = r.get(2)?;
                Ok(RelatedMemo {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    preview: preview(&body, 120),
                    reason: r.get(4)?,
                    created_at: r.get(3)?,
                })
            },
        )?;
        let job = db.get("SELECT status, last_error FROM ai_jobs WHERE memo_id = ?", [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let ai_error = match job {
            Some((status, err)) if status == "failed" => err,
            _ => None,
        };
        Ok(Some(MemoDetail { memo, related, ai_error }))
    }

    /// `sticky_only`: 스티커 메모만.
    pub fn list_memos(
        &self,
        tag_id: Option<i64>,
        sticky_only: bool,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<(Vec<MemoSummary>, i64)> {
        let limit = limit.unwrap_or(200).clamp(1, 500);
        let offset = offset.unwrap_or(0).clamp(0, 1_000_000_000);
        let filter = "WHERE m.deleted_at IS NULL
          AND (?1 IS NULL OR EXISTS (SELECT 1 FROM memo_tags mt WHERE mt.memo_id = m.id AND mt.tag_id = ?1))
          AND (?2 = 0 OR EXISTS (SELECT 1 FROM stickies st WHERE st.memo_id = m.id))";
        let db = self.db()?;
        let rows = db.all(
            &format!("{MEMO_SELECT} {filter} ORDER BY m.updated_at DESC, m.id DESC LIMIT ?3 OFFSET ?4"),
            params![tag_id, sticky_only, limit, offset],
            memo_row,
        )?;
        let total: i64 =
            db.get(&format!("SELECT count(*) FROM memos m {filter}"), params![tag_id, sticky_only], |r| r.get(0))?.unwrap_or(0);
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let mut tags = self.tags_for(&ids)?;
        let items = rows
            .into_iter()
            .map(|r| {
                let t = tags.remove(&r.id).unwrap_or_default();
                self.summary(&r, t)
            })
            .collect();
        Ok((items, total))
    }

    pub fn memo_count(&self) -> Result<i64> {
        Ok(self.db()?.get("SELECT count(*) FROM memos WHERE deleted_at IS NULL", [], |r| r.get(0))?.unwrap_or(0))
    }

    /// 사용자가 정한 제목은 AI가 다시 덮어쓰지 않는다. 비우면 '제목 없음'으로 고정된다.
    pub fn set_title(&self, id: i64, raw_title: Option<&str>) -> Result<Memo> {
        let title = raw_title.map(|t| one_line(t, 80)).filter(|t| !t.is_empty());
        let changes = self
            .db()?
            .run("UPDATE memos SET title = ?, title_source = 'user' WHERE id = ? AND deleted_at IS NULL", params![title, id])?;
        if changes == 0 {
            return Err(not_found());
        }
        self.get_memo(id)?.ok_or_else(not_found)
    }

    pub fn add_tag(&self, id: i64, raw_name: &str) -> Result<Memo> {
        let name = clean_tag_name(raw_name).ok_or_else(|| RpcError::invalid("태그 이름이 비어 있습니다."))?;
        let db = self.db()?;
        db.tx(|| {
            self.require_memo(id)?;
            let tag_id = self.ensure_tag(&name)?;
            db.run(
                "INSERT INTO memo_tags (memo_id, tag_id, source, created_at) VALUES (?, ?, 'user', ?)
                 ON CONFLICT (memo_id, tag_id) DO UPDATE SET source = 'user'",
                params![id, tag_id, self.now()],
            )?;
            db.run("DELETE FROM tag_suppressions WHERE memo_id = ? AND norm = ?", params![id, tag_norm(&name)])?;
            Ok(())
        })?;
        self.get_memo(id)?.ok_or_else(not_found)
    }

    /// 사용자가 뗀 태그는 기억해 두고 자동 처리가 다시 붙이지 않게 한다.
    pub fn remove_tag(&self, id: i64, tag_id: i64) -> Result<Memo> {
        let db = self.db()?;
        db.tx(|| {
            self.require_memo(id)?;
            let norm: Option<String> = db.get("SELECT norm FROM tags WHERE id = ?", [tag_id], |r| r.get(0))?;
            db.run("DELETE FROM memo_tags WHERE memo_id = ? AND tag_id = ?", params![id, tag_id])?;
            if let Some(norm) = norm {
                db.run("INSERT OR IGNORE INTO tag_suppressions (memo_id, norm) VALUES (?, ?)", params![id, norm])?;
            }
            self.drop_orphan_tags()
        })?;
        self.get_memo(id)?.ok_or_else(not_found)
    }

    pub fn hide_related(&self, id: i64, related_id: i64) -> Result<()> {
        if id == related_id {
            return Ok(());
        }
        let (a, b) = if id < related_id { (id, related_id) } else { (related_id, id) };
        let db = self.db()?;
        db.tx(|| {
            db.run("DELETE FROM memo_links WHERE a = ? AND b = ?", params![a, b])?;
            if db.exists("SELECT 1 FROM memos WHERE id = ?", [a])? && db.exists("SELECT 1 FROM memos WHERE id = ?", [b])? {
                db.run("INSERT OR IGNORE INTO hidden_links (a, b, created_at) VALUES (?, ?, ?)", params![a, b, self.now()])?;
            }
            Ok(())
        })
    }

    pub fn list_tags(&self) -> Result<Vec<TagInfo>> {
        self.db()?.all(
            "SELECT t.id, t.name, count(*) AS n
               FROM tags t JOIN memo_tags mt ON mt.tag_id = t.id JOIN memos m ON m.id = mt.memo_id
              WHERE m.deleted_at IS NULL
              GROUP BY t.id
              ORDER BY n DESC, t.name",
            [],
            |r| Ok(TagInfo { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }),
        )
    }

    // ───────────────────────── 검색 ─────────────────────────

    /// 공백으로 나눈 조각이 모두 본문에 글자 그대로(대소문자 무시) 들어 있는 메모.
    /// 3글자 이상 조각은 trigram 색인으로, 짧은 조각은 본문을 직접 훑어 찾는다.
    pub fn search(&self, query: &str, limit: Option<i64>, tag_id: Option<i64>, sticky_only: bool) -> Result<Vec<SearchHit>> {
        let terms = split_terms(query);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let limit = limit.unwrap_or(50).clamp(1, 200) as usize;
        let rows = self.search_rows(&terms, tag_id, sticky_only, limit)?;
        let hits: Vec<_> = rows.into_iter().filter(|r| contains_all(&r.body, &terms)).take(limit).collect();
        let ids: Vec<i64> = hits.iter().map(|r| r.id).collect();
        let mut tags = self.tags_for(&ids)?;
        Ok(hits
            .into_iter()
            .map(|r| {
                let ranges = find_ranges(&r.body, &terms);
                SearchHit {
                    id: r.id,
                    title: r.title,
                    first_line: first_line(&r.body),
                    segments: build_snippet(&r.body, &ranges),
                    match_count: ranges.len() as i64,
                    created_at: r.created_at,
                    updated_at: r.updated_at,
                    tags: tags.remove(&r.id).unwrap_or_default(),
                }
            })
            .collect())
    }

    fn search_rows(&self, terms: &[String], tag_id: Option<i64>, sticky_only: bool, limit: usize) -> Result<Vec<SearchRow>> {
        let long: Vec<&String> = terms.iter().filter(|t| cp_len(t) >= 3).collect();
        let build = |use_fts: bool| -> Result<Vec<SearchRow>> {
            let mut params: Vec<SqlValue> = Vec::new();
            let fts_terms: Vec<&String> = if use_fts { long.clone() } else { vec![] };
            let scan_terms: Vec<&String> =
                if use_fts { terms.iter().filter(|t| cp_len(t) < 3).collect() } else { terms.iter().collect() };
            let mut sql = if !fts_terms.is_empty() {
                let q = fts_terms.iter().map(|t| format!("\"{}\"", t.replace('"', "\"\""))).collect::<Vec<_>>().join(" AND ");
                params.push(SqlValue::Text(q));
                "SELECT m.id, m.body, m.title, m.created_at, m.updated_at
                   FROM memo_fts JOIN memos m ON m.id = memo_fts.rowid
                  WHERE memo_fts MATCH ? AND m.deleted_at IS NULL"
                    .to_string()
            } else {
                "SELECT m.id, m.body, m.title, m.created_at, m.updated_at FROM memos m WHERE m.deleted_at IS NULL".to_string()
            };
            for t in scan_terms {
                sql.push_str(" AND instr(jot_fold(m.body), ?) > 0");
                params.push(SqlValue::Text(fold(t)));
            }
            if let Some(tag) = tag_id {
                sql.push_str(" AND EXISTS (SELECT 1 FROM memo_tags mt WHERE mt.memo_id = m.id AND mt.tag_id = ?)");
                params.push(SqlValue::Integer(tag));
            }
            if sticky_only {
                sql.push_str(" AND EXISTS (SELECT 1 FROM stickies st WHERE st.memo_id = m.id)");
            }
            sql.push_str(" ORDER BY m.updated_at DESC, m.id DESC LIMIT ?");
            params.push(SqlValue::Integer((limit * 2 + 10) as i64));
            self.db()?.all(&sql, params_from_iter(params), |r| {
                Ok(SearchRow {
                    id: r.get(0)?,
                    body: r.get(1)?,
                    title: r.get(2)?,
                    created_at: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            })
        };
        // 색인 질의가 실패해도 검색은 계속된다(전체 훑기).
        build(true).or_else(|_| build(false))
    }

    // ───────────────────────── 스티커 ─────────────────────────

    /// 새 스티커 메모: 메모와 스티커를 한 번에 만든다. 빈 본문은 저장하지 않는다.
    pub fn create_sticky(&self, raw_body: &str, color: StickyColor, on_top: bool, bounds: Option<(i64, i64, i64, i64)>) -> Result<Memo> {
        let body = normalize_body(raw_body);
        if is_blank(&body) {
            return Err(RpcError::empty("빈 메모는 저장하지 않습니다."));
        }
        let now = self.now();
        let db = self.db()?;
        let (x, y, w, h) = match bounds {
            Some((x, y, w, h)) => (Some(x), Some(y), Some(w), Some(h)),
            None => (None, None, None, None),
        };
        let id = db.tx(|| {
            db.run("INSERT INTO memos (body, created_at, updated_at) VALUES (?, ?, ?)", params![body, now, now])?;
            let id = db.last_insert_rowid();
            self.enqueue(id, 1, now)?;
            db.run(
                "INSERT INTO stickies (memo_id, color, open, on_top, x, y, w, h, created_at, updated_at)
                 VALUES (?, ?, 1, ?, ?, ?, ?, ?, ?, ?)",
                params![id, color.as_str(), on_top, x, y, w, h, now, now],
            )?;
            Ok(id)
        })?;
        self.get_memo(id)?.ok_or_else(not_found)
    }

    /// 있는 메모를 바탕화면에 띄운다. 처음이면 스티커를 만들고(색은 color, 없으면 노랑), 이미 스티커면 연다.
    pub fn open_sticky(&self, memo_id: i64, color: Option<StickyColor>) -> Result<Sticky> {
        let now = self.now();
        let db = self.db()?;
        db.tx(|| {
            self.require_memo(memo_id)?;
            db.run(
                "INSERT INTO stickies (memo_id, color, open, created_at, updated_at) VALUES (?, ?, 1, ?, ?)
                 ON CONFLICT (memo_id) DO UPDATE SET open = 1, updated_at = excluded.updated_at",
                params![memo_id, color.unwrap_or_default().as_str(), now, now],
            )?;
            if let Some(c) = color {
                db.run("UPDATE stickies SET color = ? WHERE memo_id = ?", params![c.as_str(), memo_id])?;
            }
            Ok(())
        })?;
        self.get_sticky(memo_id)?.ok_or_else(not_found)
    }

    pub fn update_sticky(&self, memo_id: i64, patch: &StickyPatch) -> Result<Sticky> {
        let db = self.db()?;
        db.tx(|| {
            if !db.exists(
                "SELECT 1 FROM stickies s JOIN memos m ON m.id = s.memo_id WHERE s.memo_id = ? AND m.deleted_at IS NULL",
                [memo_id],
            )? {
                return Err(RpcError::not_found("스티커 메모를 찾을 수 없습니다."));
            }
            let now = self.now();
            if let Some(c) = patch.color {
                db.run("UPDATE stickies SET color = ?, updated_at = ? WHERE memo_id = ?", params![c.as_str(), now, memo_id])?;
            }
            if let Some(open) = patch.open {
                db.run("UPDATE stickies SET open = ?, updated_at = ? WHERE memo_id = ?", params![open, now, memo_id])?;
            }
            if let Some(on_top) = patch.on_top {
                db.run("UPDATE stickies SET on_top = ?, updated_at = ? WHERE memo_id = ?", params![on_top, now, memo_id])?;
            }
            if let Some((x, y, w, h)) = patch.bounds {
                db.run("UPDATE stickies SET x = ?, y = ?, w = ?, h = ? WHERE memo_id = ?", params![x, y, w, h, memo_id])?;
            }
            Ok(())
        })?;
        self.get_sticky(memo_id)?.ok_or_else(not_found)
    }

    /// 스티커 떼기: 메모는 그대로 두고 스티커 정보(색·자리)만 지운다.
    pub fn remove_sticky(&self, memo_id: i64) -> Result<()> {
        self.db()?.run("DELETE FROM stickies WHERE memo_id = ?", [memo_id])?;
        Ok(())
    }

    pub fn get_sticky(&self, memo_id: i64) -> Result<Option<Sticky>> {
        self.db()?.get(&format!("{STICKY_SELECT} WHERE s.memo_id = ? AND m.deleted_at IS NULL"), [memo_id], sticky_row)
    }

    /// 지우지 않은 메모의 스티커(만든 순). `open_only` 면 바탕화면에 떠 있는 것만.
    pub fn list_stickies(&self, open_only: bool) -> Result<Vec<Sticky>> {
        self.db()?.all(
            &format!("{STICKY_SELECT} WHERE m.deleted_at IS NULL AND (?1 = 0 OR s.open = 1) ORDER BY s.created_at, s.memo_id"),
            [open_only],
            sticky_row,
        )
    }

    // ───────────────────────── 초안 ─────────────────────────

    pub fn save_draft(&self, id: &str, raw_body: &str) -> Result<Option<Draft>> {
        if !DRAFT_ID.is_match(id) {
            return Err(RpcError::invalid("초안 식별자가 올바르지 않습니다."));
        }
        let body = raw_body.replace("\r\n", "\n").replace('\r', "\n");
        let db = self.db()?;
        if is_blank(&body) {
            db.run("DELETE FROM drafts WHERE id = ?", [id])?;
            return Ok(None);
        }
        let now = self.now();
        db.run(
            "INSERT INTO drafts (id, body, created_at, updated_at) VALUES (?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
            params![id, body, now, now],
        )?;
        self.get_draft(id)
    }

    pub fn get_draft(&self, id: &str) -> Result<Option<Draft>> {
        self.db()?.get("SELECT id, body, created_at, updated_at FROM drafts WHERE id = ?", [id], draft_row)
    }

    pub fn list_drafts(&self) -> Result<Vec<Draft>> {
        self.db()?.all("SELECT id, body, created_at, updated_at FROM drafts ORDER BY updated_at DESC", [], draft_row)
    }

    pub fn delete_draft(&self, id: &str) -> Result<()> {
        self.db()?.run("DELETE FROM drafts WHERE id = ?", [id])?;
        Ok(())
    }

    // ───────────────────────── 설정 ─────────────────────────

    pub fn get_settings(&self) -> Result<Settings> {
        let raw: Option<String> = self.db()?.get("SELECT value FROM settings WHERE key = 'app'", [], |r| r.get(0))?;
        let stored = raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
        Ok(merge_settings(&stored))
    }

    pub fn update_settings(&self, patch: &Value) -> Result<Settings> {
        let next = apply_patch(&self.get_settings()?, patch)?;
        let json = serde_json::to_string(&next).map_err(|e| RpcError::internal(e.to_string()))?;
        self.db()?.run(
            "INSERT INTO settings (key, value) VALUES ('app', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [json],
        )?;
        Ok(next)
    }

    // ───────────────────────── AI 작업 큐 ─────────────────────────

    fn enqueue(&self, memo_id: i64, revision: i64, not_before: i64) -> Result<()> {
        self.db()?.run(
            "INSERT INTO ai_jobs (memo_id, revision, status, attempts, not_before, last_error, updated_at)
             VALUES (?, ?, 'pending', 0, ?, NULL, ?)
             ON CONFLICT (memo_id) DO UPDATE SET
               revision = excluded.revision, status = 'pending', attempts = 0,
               not_before = excluded.not_before, last_error = NULL, updated_at = excluded.updated_at",
            params![memo_id, revision, not_before, self.now()],
        )?;
        Ok(())
    }

    pub fn next_job(&self, now: i64) -> Result<Option<Job>> {
        self.db()?.get(
            "SELECT j.memo_id, j.revision, j.attempts
               FROM ai_jobs j JOIN memos m ON m.id = j.memo_id
              WHERE j.status = 'pending' AND j.not_before <= ? AND m.deleted_at IS NULL AND m.revision = j.revision
              ORDER BY j.not_before, j.memo_id
              LIMIT 1",
            [now],
            |r| Ok(Job { memo_id: r.get(0)?, revision: r.get(1)?, attempts: r.get(2)? }),
        )
    }

    /// 다음 대기 작업이 실행 가능해지는 시각.
    pub fn next_due_at(&self) -> Result<Option<i64>> {
        Ok(self
            .db()?
            .get(
                "SELECT min(j.not_before) FROM ai_jobs j JOIN memos m ON m.id = j.memo_id
                  WHERE j.status = 'pending' AND m.deleted_at IS NULL",
                [],
                |r| r.get::<_, Option<i64>>(0),
            )?
            .flatten())
    }

    pub fn mark_running(&self, job: &Job) -> Result<bool> {
        Ok(self.db()?.run(
            "UPDATE ai_jobs SET status = 'running', updated_at = ? WHERE memo_id = ? AND revision = ? AND status = 'pending'",
            params![self.now(), job.memo_id, job.revision],
        )? == 1)
    }

    /// 연결 문제: 시도 횟수를 올리지 않고 대기열로 돌린다.
    pub fn requeue(&self, job: &Job, not_before: i64) -> Result<()> {
        self.db()?.run(
            "UPDATE ai_jobs SET status = 'pending', not_before = ?, updated_at = ?
              WHERE memo_id = ? AND revision = ? AND status = 'running'",
            params![not_before, self.now(), job.memo_id, job.revision],
        )?;
        Ok(())
    }

    pub fn fail_job(&self, job: &Job, error: &str, last: bool, not_before: i64) -> Result<()> {
        self.db()?.run(
            "UPDATE ai_jobs SET status = ?, attempts = attempts + 1, last_error = ?, not_before = ?, updated_at = ?
              WHERE memo_id = ? AND revision = ? AND status = 'running'",
            params![if last { "failed" } else { "pending" }, one_line(error, 300), not_before, self.now(), job.memo_id, job.revision],
        )?;
        Ok(())
    }

    pub fn reset_running(&self) -> Result<()> {
        self.db()?.run("UPDATE ai_jobs SET status = 'pending' WHERE status = 'running'", [])?;
        Ok(())
    }

    pub fn retry_failed(&self, memo_id: Option<i64>) -> Result<usize> {
        let db = self.db()?;
        if let Some(id) = memo_id {
            let revision: Option<i64> = db.get("SELECT revision FROM memos WHERE id = ? AND deleted_at IS NULL", [id], |r| r.get(0))?;
            let revision = revision.ok_or_else(not_found)?;
            self.enqueue(id, revision, 0)?;
            return Ok(1);
        }
        db.run("UPDATE ai_jobs SET status = 'pending', attempts = 0, not_before = 0, last_error = NULL WHERE status = 'failed'", [])
    }

    /// 대기 중인 작업을 지금 바로 실행 가능하게 당긴다(다시 시도 버튼).
    pub fn expedite(&self) -> Result<()> {
        self.db()?.run("UPDATE ai_jobs SET not_before = 0 WHERE status = 'pending' AND not_before > ?", [self.now()])?;
        Ok(())
    }

    pub fn reanalyze_all(&self) -> Result<usize> {
        self.db()?.run(
            "INSERT INTO ai_jobs (memo_id, revision, status, attempts, not_before, last_error, updated_at)
             SELECT id, revision, 'pending', 0, created_at, NULL, ? FROM memos WHERE deleted_at IS NULL
             ON CONFLICT (memo_id) DO UPDATE SET
               revision = excluded.revision, status = 'pending', attempts = 0,
               not_before = excluded.not_before, last_error = NULL, updated_at = excluded.updated_at",
            [self.now()],
        )
    }

    pub fn job_counts(&self) -> Result<JobCounts> {
        let rows = self.db()?.all(
            "SELECT j.status, count(*) FROM ai_jobs j JOIN memos m ON m.id = j.memo_id
              WHERE m.deleted_at IS NULL GROUP BY j.status",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )?;
        let mut c = JobCounts::default();
        for (status, n) in rows {
            match status.as_str() {
                "pending" => c.pending = n,
                "failed" => c.failed = n,
                "running" => c.running = n,
                _ => {}
            }
        }
        Ok(c)
    }

    /// (id, body, revision)
    pub fn memo_for_ai(&self, id: i64) -> Result<Option<(i64, String, i64)>> {
        self.db()?.get("SELECT id, body, revision FROM memos WHERE id = ? AND deleted_at IS NULL", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
    }

    pub fn corpus(&self, exclude_id: i64) -> Result<Vec<CorpusMemo>> {
        self.db()?.all(
            "SELECT id, body, title, created_at FROM memos WHERE deleted_at IS NULL AND id != ?",
            [exclude_id],
            |r| Ok(CorpusMemo { id: r.get(0)?, body: r.get(1)?, title: r.get(2)?, created_at: r.get(3)? }),
        )
    }

    pub fn embeddings(&self, model: &str, exclude_id: i64) -> Result<Vec<(i64, Vec<f32>)>> {
        self.db()?.all(
            "SELECT e.memo_id, e.vec FROM memo_embeddings e JOIN memos m ON m.id = e.memo_id
              WHERE e.model = ? AND m.deleted_at IS NULL AND e.memo_id != ?",
            params![model, exclude_id],
            |r| {
                let bytes: Vec<u8> = r.get(1)?;
                Ok((r.get(0)?, bytes_to_vec(&bytes)))
            },
        )
    }

    pub fn hidden_partners(&self, id: i64) -> Result<HashSet<i64>> {
        Ok(self
            .db()?
            .all("SELECT CASE WHEN a = ?1 THEN b ELSE a END FROM hidden_links WHERE a = ?1 OR b = ?1", [id], |r| r.get(0))?
            .into_iter()
            .collect())
    }

    pub fn tag_names(&self, ids: &[i64]) -> Result<HashMap<i64, Vec<String>>> {
        Ok(self.tags_for(ids)?.into_iter().map(|(id, tags)| (id, tags.into_iter().map(|t| t.name).collect())).collect())
    }

    pub fn top_tag_names(&self, limit: usize) -> Result<Vec<String>> {
        Ok(self.list_tags()?.into_iter().take(limit).map(|t| t.name).collect())
    }

    /// 분석 결과를 한 트랜잭션으로 반영한다. 그사이 메모가 편집·삭제되었으면 아무것도 바꾸지 않는다.
    /// AI 출처 정보만 갈아 끼우므로 몇 번을 다시 반영해도 결과가 같다.
    pub fn apply_analysis(&self, job: &Job, result: &AnalysisResult) -> Result<Applied> {
        let db = self.db()?;
        db.tx(|| {
            let memo = db.get("SELECT revision, deleted_at, title_source FROM memos WHERE id = ?", [job.memo_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?))
            })?;
            let fresh = matches!(&memo, Some((rev, None, _)) if *rev == job.revision) && result.revision == job.revision;
            if !fresh {
                db.run(
                    "UPDATE ai_jobs SET status = 'pending' WHERE memo_id = ? AND revision = ? AND status = 'running'",
                    params![job.memo_id, job.revision],
                )?;
                return Ok(Applied::Stale);
            }
            let title_source = memo.and_then(|m| m.2);
            let now = self.now();
            if title_source.as_deref() != Some("user")
                && let Some(title) = result.title.as_deref().filter(|t| !t.is_empty())
            {
                db.run("UPDATE memos SET title = ?, title_source = 'ai' WHERE id = ?", params![title, job.memo_id])?;
            }

            db.run("DELETE FROM memo_tags WHERE memo_id = ? AND source = 'ai'", [job.memo_id])?;
            let suppressed: HashSet<String> =
                db.all("SELECT norm FROM tag_suppressions WHERE memo_id = ?", [job.memo_id], |r| r.get(0))?.into_iter().collect();
            for raw in &result.tags {
                let Some(name) = clean_tag_name(raw) else { continue };
                if suppressed.contains(&tag_norm(&name)) {
                    continue;
                }
                let tag_id = self.ensure_tag(&name)?;
                db.run(
                    "INSERT INTO memo_tags (memo_id, tag_id, source, created_at) VALUES (?, ?, 'ai', ?)
                     ON CONFLICT (memo_id, tag_id) DO NOTHING",
                    params![job.memo_id, tag_id, now],
                )?;
            }

            db.run("DELETE FROM memo_links WHERE source_memo_id = ?", [job.memo_id])?;
            for (rel_id, reason) in &result.related {
                let rel_id = *rel_id;
                if rel_id == job.memo_id {
                    continue;
                }
                let (a, b) = if job.memo_id < rel_id { (job.memo_id, rel_id) } else { (rel_id, job.memo_id) };
                if !db.exists("SELECT 1 FROM memos WHERE id = ? AND deleted_at IS NULL", [rel_id])? {
                    continue;
                }
                if db.exists("SELECT 1 FROM hidden_links WHERE a = ? AND b = ?", params![a, b])? {
                    continue;
                }
                db.run(
                    "INSERT INTO memo_links (a, b, source_memo_id, reason, created_at) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (a, b) DO UPDATE SET
                       source_memo_id = excluded.source_memo_id, reason = excluded.reason, created_at = excluded.created_at",
                    params![a, b, job.memo_id, reason, now],
                )?;
            }

            if let Some((model, vec)) = &result.embedding {
                db.run(
                    "INSERT INTO memo_embeddings (memo_id, revision, model, dim, vec) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (memo_id) DO UPDATE SET
                       revision = excluded.revision, model = excluded.model, dim = excluded.dim, vec = excluded.vec",
                    params![job.memo_id, job.revision, model, vec.len() as i64, vec_to_bytes(vec)],
                )?;
            }

            db.run(
                "UPDATE ai_jobs SET status = 'done', attempts = 0, last_error = NULL, updated_at = ?
                  WHERE memo_id = ? AND revision = ?",
                params![now, job.memo_id, job.revision],
            )?;
            self.drop_orphan_tags()?;
            Ok(Applied::Applied)
        })
    }

    /// 내보내기용: 지우지 않은 모든 메모(오래된 순)와 태그.
    pub fn export_rows(&self) -> Result<Vec<Memo>> {
        let rows = self.db()?.all(&format!("{MEMO_SELECT} WHERE m.deleted_at IS NULL ORDER BY m.created_at, m.id"), [], memo_row)?;
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let mut tags = self.tags_for(&ids)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let t = tags.remove(&r.id).unwrap_or_default();
                self.memo(r, t)
            })
            .collect())
    }

    // ───────────────────────── 내부 ─────────────────────────

    fn require_memo(&self, id: i64) -> Result<()> {
        if !self.db()?.exists("SELECT 1 FROM memos WHERE id = ? AND deleted_at IS NULL", [id])? {
            return Err(not_found());
        }
        Ok(())
    }

    fn ensure_tag(&self, name: &str) -> Result<i64> {
        let norm = tag_norm(name);
        let db = self.db()?;
        db.run(
            "INSERT INTO tags (name, norm, created_at) VALUES (?, ?, ?) ON CONFLICT (norm) DO NOTHING",
            params![name, norm, self.now()],
        )?;
        db.get("SELECT id FROM tags WHERE norm = ?", [norm], |r| r.get(0))?
            .ok_or_else(|| RpcError::internal("태그를 만들지 못했습니다."))
    }

    fn drop_orphan_tags(&self) -> Result<()> {
        self.db()?.run("DELETE FROM tags WHERE NOT EXISTS (SELECT 1 FROM memo_tags mt WHERE mt.tag_id = tags.id)", [])?;
        Ok(())
    }

    fn tags_for(&self, ids: &[i64]) -> Result<HashMap<i64, Vec<TagRef>>> {
        let mut map: HashMap<i64, Vec<TagRef>> = HashMap::new();
        if ids.is_empty() {
            return Ok(map);
        }
        let json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
        let rows = self.db()?.all(
            "SELECT mt.memo_id, t.id, t.name, mt.source
               FROM memo_tags mt JOIN tags t ON t.id = mt.tag_id
              WHERE mt.memo_id IN (SELECT value FROM json_each(?))
              ORDER BY mt.created_at, t.name",
            [json],
            |r| {
                let source: String = r.get(3)?;
                Ok((r.get::<_, i64>(0)?, TagRef { id: r.get(1)?, name: r.get(2)?, source: Source::parse(&source).unwrap_or(Source::User) }))
            },
        )?;
        for (memo_id, tag) in rows {
            map.entry(memo_id).or_default().push(tag);
        }
        Ok(map)
    }

    fn summary(&self, row: &MemoRow, tags: Vec<TagRef>) -> MemoSummary {
        let ai = if !self.ai_enabled {
            MemoAiState::Off
        } else {
            match row.job_status.as_deref() {
                Some("pending") => MemoAiState::Pending,
                Some("running") => MemoAiState::Running,
                Some("failed") => MemoAiState::Failed,
                _ => MemoAiState::Done,
            }
        };
        MemoSummary {
            id: row.id,
            title: row.title.clone(),
            title_source: row.title_source,
            preview: preview(&row.body, 140),
            created_at: row.created_at,
            updated_at: row.updated_at,
            tags,
            ai,
            related_count: row.related_count,
            sticky: row.sticky.clone(),
        }
    }

    fn memo(&self, row: MemoRow, tags: Vec<TagRef>) -> Memo {
        let summary = self.summary(&row, tags);
        Memo::new(summary, row.body, row.revision)
    }
}

struct SearchRow {
    id: i64,
    body: String,
    title: Option<String>,
    created_at: i64,
    updated_at: i64,
}

/// 임베딩은 Float32 리틀 엔디언으로 저장한다(Electron 판과 같은 형식).
fn vec_to_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn bytes_to_vec(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}
