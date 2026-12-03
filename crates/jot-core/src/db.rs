use crate::errors::{Result, RpcError};
use crate::text::fold;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, Params, Row};
use std::cell::Cell;
use std::path::Path;

/// 스키마 이력. 순서대로 한 번씩 적용하고 PRAGMA user_version 에 기록한다.
/// 이미 배포한 항목은 고치지 말고 새 항목을 뒤에 붙인다(Electron 판의 jot.db 를 그대로 연다).
const MIGRATIONS: &[&str] = &[r#"
  CREATE TABLE memos (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    body         TEXT    NOT NULL,
    title        TEXT,
    title_source TEXT CHECK (title_source IN ('ai', 'user')),
    revision     INTEGER NOT NULL DEFAULT 1,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    deleted_at   INTEGER
  );
  CREATE INDEX memos_recent ON memos (deleted_at, updated_at DESC);

  -- 전체 본문 부분 검색: trigram 은 단어 중간 일치와 대소문자 무시를 지원한다.
  CREATE VIRTUAL TABLE memo_fts USING fts5 (
    body, content = 'memos', content_rowid = 'id', tokenize = 'trigram'
  );
  CREATE TRIGGER memos_fts_insert AFTER INSERT ON memos BEGIN
    INSERT INTO memo_fts (rowid, body) VALUES (new.id, new.body);
  END;
  CREATE TRIGGER memos_fts_delete AFTER DELETE ON memos BEGIN
    INSERT INTO memo_fts (memo_fts, rowid, body) VALUES ('delete', old.id, old.body);
  END;
  CREATE TRIGGER memos_fts_update AFTER UPDATE OF body ON memos BEGIN
    INSERT INTO memo_fts (memo_fts, rowid, body) VALUES ('delete', old.id, old.body);
    INSERT INTO memo_fts (rowid, body) VALUES (new.id, new.body);
  END;

  CREATE TABLE tags (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL,
    norm       TEXT    NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
  );
  CREATE TABLE memo_tags (
    memo_id    INTEGER NOT NULL REFERENCES memos (id) ON DELETE CASCADE,
    tag_id     INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    source     TEXT    NOT NULL CHECK (source IN ('ai', 'user')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (memo_id, tag_id)
  );
  CREATE INDEX memo_tags_tag ON memo_tags (tag_id);
  -- 사용자가 뗀 태그: 자동 처리가 다시 붙이지 않는다.
  CREATE TABLE tag_suppressions (
    memo_id INTEGER NOT NULL REFERENCES memos (id) ON DELETE CASCADE,
    norm    TEXT    NOT NULL,
    PRIMARY KEY (memo_id, norm)
  );

  -- 관련 메모 쌍(a < b). source_memo_id 는 이 연결을 만든 분석의 메모.
  CREATE TABLE memo_links (
    a              INTEGER NOT NULL REFERENCES memos (id) ON DELETE CASCADE,
    b              INTEGER NOT NULL REFERENCES memos (id) ON DELETE CASCADE,
    source_memo_id INTEGER NOT NULL,
    reason         TEXT    NOT NULL,
    created_at     INTEGER NOT NULL,
    PRIMARY KEY (a, b),
    CHECK (a < b)
  );
  CREATE INDEX memo_links_b ON memo_links (b);
  -- 사용자가 숨긴 추천: 자동 처리가 되살리지 않는다.
  CREATE TABLE hidden_links (
    a          INTEGER NOT NULL REFERENCES memos (id) ON DELETE CASCADE,
    b          INTEGER NOT NULL REFERENCES memos (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (a, b),
    CHECK (a < b)
  );

  CREATE TABLE memo_embeddings (
    memo_id  INTEGER PRIMARY KEY REFERENCES memos (id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    model    TEXT    NOT NULL,
    dim      INTEGER NOT NULL,
    vec      BLOB    NOT NULL
  );

  -- 메모마다 한 줄. 편집하면 revision 이 올라가고 다시 pending 이 된다.
  CREATE TABLE ai_jobs (
    memo_id    INTEGER PRIMARY KEY REFERENCES memos (id) ON DELETE CASCADE,
    revision   INTEGER NOT NULL,
    status     TEXT    NOT NULL CHECK (status IN ('pending', 'running', 'done', 'failed')),
    attempts   INTEGER NOT NULL DEFAULT 0,
    not_before INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    updated_at INTEGER NOT NULL
  );
  CREATE INDEX ai_jobs_queue ON ai_jobs (status, not_before);

  CREATE TABLE drafts (
    id         TEXT    PRIMARY KEY,
    body       TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
  );

  CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
  );
"#, r#"
  -- 스티커 메모: 바탕화면에 붙여 두는 메모. 본문은 memos 에 있고 여기는 창 상태만 둔다.
  -- open = 바탕화면에 떠 있는지. x, y 는 물리 좌표, w, h 는 논리 크기(없으면 앱이 정한다).
  CREATE TABLE stickies (
    memo_id    INTEGER PRIMARY KEY REFERENCES memos (id) ON DELETE CASCADE,
    color      TEXT    NOT NULL,
    open       INTEGER NOT NULL DEFAULT 1,
    on_top     INTEGER NOT NULL DEFAULT 0,
    x          INTEGER,
    y          INTEGER,
    w          INTEGER,
    h          INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
  );
"#];

pub struct Db {
    conn: Connection,
    depth: Cell<u32>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.create_scalar_function("jot_fold", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
            let v: Option<String> = ctx.get(0)?;
            Ok(v.map(|s| fold(&s)))
        })?;
        conn.set_prepared_statement_cache_capacity(64);
        let db = Db { conn, depth: Cell::new(0) };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let current: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (v, sql) in MIGRATIONS.iter().enumerate().skip(current.max(0) as usize) {
            self.tx(|| {
                self.conn.execute_batch(sql)?;
                self.conn.execute_batch(&format!("PRAGMA user_version = {}", v + 1))?;
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn all<T, P: Params>(&self, sql: &str, params: P, map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map(params, map)?;
        Ok(rows.collect::<rusqlite::Result<Vec<T>>>()?)
    }

    pub fn get<T, P: Params>(&self, sql: &str, params: P, map: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>) -> Result<Option<T>> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        Ok(stmt.query_row(params, map).optional()?)
    }

    pub fn exists<P: Params>(&self, sql: &str, params: P) -> Result<bool> {
        Ok(self.get(sql, params, |_| Ok(()))?.is_some())
    }

    /// 바뀐 줄 수.
    pub fn run<P: Params>(&self, sql: &str, params: P) -> Result<usize> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        Ok(stmt.execute(params)?)
    }

    pub fn last_insert_rowid(&self) -> i64 {
        self.conn.last_insert_rowid()
    }

    /// 즉시 쓰기 잠금을 잡는 트랜잭션. 안쪽에서 다시 부르면 바깥 트랜잭션에 합류한다.
    pub fn tx<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.depth.get() > 0 {
            return f();
        }
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        self.depth.set(1);
        let r = f();
        self.depth.set(0);
        match r {
            Ok(v) => {
                if let Err(e) = self.conn.execute_batch("COMMIT") {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    return Err(RpcError::from(e));
                }
                Ok(v)
            }
            Err(e) => {
                // 이미 롤백되었으면 오류가 나도 괜찮다.
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn close(self) -> Result<()> {
        self.conn.close().map_err(|(_, e)| RpcError::from(e))
    }
}
