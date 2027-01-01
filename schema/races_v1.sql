-- Races that `atto test --race` and `--fuzz` found in compiled programs. Lives
-- in its own file (`races.sqlite`), so rebuilding the static index never
-- erases it.
CREATE TABLE IF NOT EXISTS race_tests_v1 (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  path TEXT NOT NULL, sha256 TEXT NOT NULL, compiler TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('race','fuzz','fuzz-race')),
  status TEXT NOT NULL CHECK(status IN ('pass','race','inconclusive')),
  arguments TEXT NOT NULL, stdin TEXT NOT NULL,
  runs INTEGER NOT NULL, orders INTEGER NOT NULL, outcomes INTEGER NOT NULL,
  exhaustive INTEGER NOT NULL CHECK(exhaustive IN (0,1)),
  limits TEXT NOT NULL, elapsed_ms INTEGER NOT NULL, tested_unix_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_race_tests_path ON race_tests_v1(path, compiler, seq);
-- One row per race, updated by every test that finds it again. `cleared_seq`
-- is the test that saw every order with the same input and did not find it.
CREATE TABLE IF NOT EXISTS race_findings_v1 (
  path TEXT NOT NULL, compiler TEXT NOT NULL,
  class TEXT NOT NULL, subject TEXT NOT NULL,
  actor TEXT, field TEXT,
  first_seq INTEGER NOT NULL, last_seq INTEGER NOT NULL, cleared_seq INTEGER,
  arguments TEXT NOT NULL, stdin TEXT NOT NULL, schedule TEXT NOT NULL,
  failed INTEGER NOT NULL CHECK(failed IN (0,1)),
  replayed INTEGER NOT NULL CHECK(replayed IN (0,1)),
  allowed INTEGER NOT NULL CHECK(allowed IN (0,1)),
  message TEXT NOT NULL, result TEXT NOT NULL, other TEXT,
  steps TEXT NOT NULL, places TEXT NOT NULL,
  PRIMARY KEY(path, compiler, class, subject)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS ix_race_findings_actor ON race_findings_v1(actor);
