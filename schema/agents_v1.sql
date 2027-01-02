-- Agent sessions v1. Lives in its own file (`agents.sqlite`), never in the
-- static index. Holds who is connected and how long calls took. Tool
-- arguments, results and error messages are never stored. A session is deleted
-- with its calls when it ends, unless the operator asked to keep a history.
CREATE TABLE IF NOT EXISTS agent_sessions_v1 (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL UNIQUE CHECK(length(session_id)=32),
  pid INTEGER NOT NULL,
  client_name TEXT NOT NULL CHECK(length(client_name)<=80),
  client_version TEXT NOT NULL CHECK(length(client_version)<=40),
  protocol TEXT NOT NULL CHECK(length(protocol)<=40),
  auto_refresh INTEGER NOT NULL CHECK(auto_refresh IN (0,1)),
  allow_pr INTEGER NOT NULL CHECK(allow_pr IN (0,1)),
  keep INTEGER NOT NULL CHECK(keep IN (0,1)), -- 1 with --agent-history
  started_ms INTEGER NOT NULL,
  last_seen_ms INTEGER NOT NULL,     -- heartbeat
  last_request_ms INTEGER NOT NULL,
  ended_ms INTEGER,
  end_reason TEXT CHECK(end_reason IN ('closed','disconnected','failed')),
  revoked_ms INTEGER,                -- set by the console, read before each request
  calls INTEGER NOT NULL DEFAULT 0, errors INTEGER NOT NULL DEFAULT 0,
  slowest_ms INTEGER NOT NULL DEFAULT 0, reply_bytes INTEGER NOT NULL DEFAULT 0
);
-- The newest calls of each session. Totals above also count pruned calls.
CREATE TABLE IF NOT EXISTS agent_calls_v1 (
  seq INTEGER NOT NULL REFERENCES agent_sessions_v1(seq) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,
  tool TEXT NOT NULL CHECK(length(tool)<=80),
  started_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL,
  ok INTEGER NOT NULL CHECK(ok IN (0,1)), reply_bytes INTEGER NOT NULL,
  PRIMARY KEY(seq, ordinal)
) WITHOUT ROWID;
