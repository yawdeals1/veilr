-- Veilr schema v1 (SRS §6.2).
--
-- PRAGMAs (journal_mode = WAL, foreign_keys = ON) are set per connection in `db.rs`,
-- because journal_mode can't change inside the migration transaction and foreign_keys
-- is not persistent. `schema_migrations` is created by the migration runner itself.

CREATE TABLE settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  schema_version INTEGER NOT NULL,
  json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE sessions (
  id TEXT PRIMARY KEY,                 -- UUID v7
  title TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active','ended','recovered')),
  started_at TEXT NOT NULL,
  ended_at TEXT,
  heartbeat_at TEXT NOT NULL,
  stt_engine TEXT NOT NULL,
  personal_context_on INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE segments (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  channel TEXT NOT NULL CHECK (channel IN ('you','them')),
  t_start_ms INTEGER NOT NULL,
  t_end_ms INTEGER NOT NULL,
  text TEXT NOT NULL,
  engine TEXT NOT NULL,
  is_echo INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_segments_session_time ON segments(session_id, t_start_ms);

CREATE TABLE exchanges (
  id TEXT PRIMARY KEY,
  session_id TEXT REFERENCES sessions(id) ON DELETE CASCADE,
  thread_id TEXT,
  mode TEXT NOT NULL,
  tier TEXT NOT NULL,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  user_text TEXT,
  response_text TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('done','cancelled','error')),
  error_code TEXT,
  input_tokens INTEGER,
  output_tokens INTEGER,
  first_token_ms INTEGER,
  total_ms INTEGER,
  created_at TEXT NOT NULL
);

CREATE TABLE rolling_summaries (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  t_from_ms INTEGER NOT NULL,
  t_to_ms INTEGER NOT NULL,
  text TEXT NOT NULL
);

CREATE TABLE notes (
  session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
  suggested_title TEXT,
  markdown TEXT NOT NULL,
  model TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE personal_docs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('profile','resume','reference')),
  name TEXT NOT NULL,
  text TEXT NOT NULL,
  char_count INTEGER NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE personal_chunks (
  id TEXT PRIMARY KEY,
  doc_id TEXT NOT NULL REFERENCES personal_docs(id) ON DELETE CASCADE,
  ord INTEGER NOT NULL,
  text TEXT NOT NULL
);

-- Full-text search over external-content tables. The content tables use TEXT primary
-- keys, so they keep an implicit rowid, which is what FTS indexes. VACUUM may renumber
-- those rowids: run `fts::rebuild_all` after any VACUUM.
CREATE VIRTUAL TABLE fts_segments USING fts5(text, content='segments', content_rowid='rowid');
CREATE VIRTUAL TABLE fts_notes USING fts5(markdown, content='notes', content_rowid='rowid');
CREATE VIRTUAL TABLE fts_chunks USING fts5(text, content='personal_chunks', content_rowid='rowid');

-- Sync triggers. Deletes through ON DELETE CASCADE fire these too. Note that
-- `INSERT OR REPLACE` does NOT fire the delete trigger (recursive_triggers is off), so
-- upserts must use `INSERT ... ON CONFLICT DO UPDATE`.

CREATE TRIGGER segments_fts_ai AFTER INSERT ON segments BEGIN
  INSERT INTO fts_segments(rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TRIGGER segments_fts_ad AFTER DELETE ON segments BEGIN
  INSERT INTO fts_segments(fts_segments, rowid, text) VALUES ('delete', old.rowid, old.text);
END;
CREATE TRIGGER segments_fts_au AFTER UPDATE OF text ON segments BEGIN
  INSERT INTO fts_segments(fts_segments, rowid, text) VALUES ('delete', old.rowid, old.text);
  INSERT INTO fts_segments(rowid, text) VALUES (new.rowid, new.text);
END;

CREATE TRIGGER notes_fts_ai AFTER INSERT ON notes BEGIN
  INSERT INTO fts_notes(rowid, markdown) VALUES (new.rowid, new.markdown);
END;
CREATE TRIGGER notes_fts_ad AFTER DELETE ON notes BEGIN
  INSERT INTO fts_notes(fts_notes, rowid, markdown) VALUES ('delete', old.rowid, old.markdown);
END;
CREATE TRIGGER notes_fts_au AFTER UPDATE OF markdown ON notes BEGIN
  INSERT INTO fts_notes(fts_notes, rowid, markdown) VALUES ('delete', old.rowid, old.markdown);
  INSERT INTO fts_notes(rowid, markdown) VALUES (new.rowid, new.markdown);
END;

CREATE TRIGGER personal_chunks_fts_ai AFTER INSERT ON personal_chunks BEGIN
  INSERT INTO fts_chunks(rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TRIGGER personal_chunks_fts_ad AFTER DELETE ON personal_chunks BEGIN
  INSERT INTO fts_chunks(fts_chunks, rowid, text) VALUES ('delete', old.rowid, old.text);
END;
CREATE TRIGGER personal_chunks_fts_au AFTER UPDATE OF text ON personal_chunks BEGIN
  INSERT INTO fts_chunks(fts_chunks, rowid, text) VALUES ('delete', old.rowid, old.text);
  INSERT INTO fts_chunks(rowid, text) VALUES (new.rowid, new.text);
END;
