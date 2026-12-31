-- Local runs v1. Lives in its own file (`runs.sqlite`), so rebuilding the
-- static index never erases it. Text a program printed is not stored: matched
-- lines keep the template from source, other lines keep a keyed hash.
CREATE TABLE IF NOT EXISTS runs_v1 (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id TEXT NOT NULL UNIQUE,
  label TEXT,
  program TEXT NOT NULL, arguments TEXT NOT NULL, command_hash TEXT NOT NULL,
  commit_sha TEXT, dirty INTEGER CHECK(dirty IN (0,1)),
  source_sha256 TEXT NOT NULL, source_changed INTEGER NOT NULL DEFAULT 0,
  index_generation INTEGER,
  status TEXT NOT NULL CHECK(status IN ('running','finished','signalled')),
  started_unix_ms INTEGER NOT NULL, updated_unix_ms INTEGER NOT NULL,
  duration_ms INTEGER, exit_code INTEGER, signal INTEGER,
  lines INTEGER NOT NULL DEFAULT 0, matched INTEGER NOT NULL DEFAULT 0,
  metrics INTEGER NOT NULL DEFAULT 0, dropped INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS ix_runs_command ON runs_v1(command_hash, seq);
-- One row per distinct message in a run. `message_key` ignores line numbers,
-- so it stays the same when unrelated edits move the statement.
CREATE TABLE IF NOT EXISTS run_messages_v1 (
  seq INTEGER NOT NULL REFERENCES runs_v1(seq) ON DELETE CASCADE,
  id INTEGER NOT NULL,
  message_key TEXT NOT NULL,
  matched TEXT NOT NULL CHECK(matched IN ('whole','part','unclear','location','none')),
  kind TEXT, unit TEXT, fn_name TEXT, line INTEGER, template TEXT, candidates TEXT,
  code TEXT, kept_text TEXT,
  stream TEXT NOT NULL CHECK(stream IN ('stdout','stderr')),
  severity INTEGER,
  count INTEGER NOT NULL,
  first_ordinal INTEGER NOT NULL, last_ordinal INTEGER NOT NULL,
  first_ms INTEGER NOT NULL, last_ms INTEGER NOT NULL,
  PRIMARY KEY(seq, id)
) WITHOUT ROWID;
-- The first few occurrences of each message, plus the last lines of the run.
CREATE TABLE IF NOT EXISTS run_events_v1 (
  seq INTEGER NOT NULL REFERENCES runs_v1(seq) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL, message_id INTEGER NOT NULL, at_ms INTEGER NOT NULL,
  trace_id TEXT, span_id TEXT, tail INTEGER NOT NULL CHECK(tail IN (0,1)),
  PRIMARY KEY(seq, ordinal)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS run_spans_v1 (
  seq INTEGER NOT NULL REFERENCES runs_v1(seq) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,
  trace_id TEXT, span_id TEXT, parent_id TEXT,
  name TEXT NOT NULL, unit TEXT, fn_name TEXT, line INTEGER,
  ended_ms INTEGER NOT NULL, duration_ns INTEGER NOT NULL,
  outcome TEXT NOT NULL, http_status INTEGER,
  PRIMARY KEY(seq, ordinal)
) WITHOUT ROWID;
-- Settings named in source. Values are only ever a keyed hash.
CREATE TABLE IF NOT EXISTS run_settings_v1 (
  seq INTEGER NOT NULL REFERENCES runs_v1(seq) ON DELETE CASCADE,
  name TEXT NOT NULL, value_hash TEXT,
  PRIMARY KEY(seq, name)
) WITHOUT ROWID;
-- What the code looked like, shared by every run of the same source.
CREATE TABLE IF NOT EXISTS run_sources_v1 (
  source_sha256 TEXT NOT NULL, unit TEXT NOT NULL, unit_sha256 TEXT NOT NULL,
  PRIMARY KEY(source_sha256, unit)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS run_functions_v1 (
  unit_sha256 TEXT NOT NULL, name TEXT NOT NULL, line INTEGER NOT NULL,
  direct INTEGER NOT NULL, on_failure INTEGER NOT NULL, unsearchable INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_run_functions ON run_functions_v1(unit_sha256, name);
CREATE TABLE IF NOT EXISTS run_scanned_v1 (unit_sha256 TEXT PRIMARY KEY) WITHOUT ROWID;
