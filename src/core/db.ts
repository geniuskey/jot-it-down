import { DatabaseSync, type StatementSync } from 'node:sqlite';
import { fold } from './text.ts';

/**
 * 스키마 이력. 순서대로 한 번씩 적용하고 PRAGMA user_version 에 기록한다.
 * 이미 배포한 항목은 고치지 말고 새 항목을 뒤에 붙인다.
 */
const MIGRATIONS: string[] = [
  `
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
  `,
];

export type Row = Record<string, unknown>;

export class Db {
  readonly raw: DatabaseSync;
  private cache = new Map<string, StatementSync>();
  private depth = 0;

  constructor(path: string) {
    this.raw = new DatabaseSync(path);
    this.raw.exec(`
      PRAGMA journal_mode = WAL;
      PRAGMA synchronous = FULL;
      PRAGMA foreign_keys = ON;
      PRAGMA busy_timeout = 5000;
    `);
    this.raw.function('jot_fold', { deterministic: true }, (s: unknown) =>
      typeof s === 'string' ? fold(s) : (s as null),
    );
    this.migrate();
  }

  private migrate() {
    const current = Number((this.raw.prepare('PRAGMA user_version').get() as Row).user_version);
    for (let v = current; v < MIGRATIONS.length; v++) {
      this.tx(() => {
        this.raw.exec(MIGRATIONS[v]);
        this.raw.exec(`PRAGMA user_version = ${v + 1}`);
      });
    }
  }

  private stmt(sql: string): StatementSync {
    let s = this.cache.get(sql);
    if (!s) {
      s = this.raw.prepare(sql);
      this.cache.set(sql, s);
    }
    return s;
  }

  all<T = Row>(sql: string, ...params: SqlParam[]): T[] {
    return this.stmt(sql).all(...params) as T[];
  }

  get<T = Row>(sql: string, ...params: SqlParam[]): T | undefined {
    return this.stmt(sql).get(...params) as T | undefined;
  }

  run(sql: string, ...params: SqlParam[]): { changes: number; lastId: number } {
    const r = this.stmt(sql).run(...params);
    return { changes: Number(r.changes), lastId: Number(r.lastInsertRowid) };
  }

  /** 즉시 쓰기 잠금을 잡는 트랜잭션. 안쪽에서 다시 부르면 바깥 트랜잭션에 합류한다. */
  tx<T>(fn: () => T): T {
    if (this.depth > 0) return fn();
    this.raw.exec('BEGIN IMMEDIATE');
    this.depth++;
    try {
      const r = fn();
      this.raw.exec('COMMIT');
      return r;
    } catch (e) {
      try {
        this.raw.exec('ROLLBACK');
      } catch {
        /* 이미 롤백됨 */
      }
      throw e;
    } finally {
      this.depth--;
    }
  }

  close() {
    this.cache.clear();
    this.raw.close();
  }
}

export type SqlParam = string | number | bigint | null | Uint8Array;
