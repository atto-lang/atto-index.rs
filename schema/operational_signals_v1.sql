-- Operational signals v1: a derived, rebuildable layer over units.source.
-- Rows are LEXICAL evidence (tokens, never compiler facts). `fn` is set only
-- when the enclosing declaration matches a compiler-indexed function.
CREATE TABLE IF NOT EXISTS op_scans_v1 (
  unit_id INTEGER PRIMARY KEY REFERENCES units(id) ON DELETE CASCADE,
  extractor INTEGER NOT NULL,
  is_test INTEGER NOT NULL CHECK(is_test IN (0,1)),
  problem TEXT
);
CREATE TABLE IF NOT EXISTS op_functions_v1 (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  name TEXT NOT NULL, last TEXT NOT NULL, fn TEXT, line INTEGER NOT NULL, end_line INTEGER NOT NULL
);
-- Calls by written name. `last` is NULL for standard-library calls, which
-- cannot name a function in the workspace.
CREATE TABLE IF NOT EXISTS op_calls_v1 (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  fn_name TEXT NOT NULL, name TEXT NOT NULL, last TEXT, line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_op_calls_unit ON op_calls_v1(unit_id, fn_name);
CREATE INDEX IF NOT EXISTS ix_op_calls_last ON op_calls_v1(last);
CREATE TABLE IF NOT EXISTS op_sites_v1 (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, name TEXT NOT NULL, fn_name TEXT NOT NULL, fn TEXT,
  line INTEGER NOT NULL, col INTEGER NOT NULL,
  severity INTEGER, template TEXT, attrs TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_op_functions_unit ON op_functions_v1(unit_id);
CREATE INDEX IF NOT EXISTS ix_op_functions_last ON op_functions_v1(last);
CREATE INDEX IF NOT EXISTS ix_op_sites_unit ON op_sites_v1(unit_id, line);
CREATE INDEX IF NOT EXISTS ix_op_sites_kind ON op_sites_v1(kind, name);
CREATE INDEX IF NOT EXISTS ix_op_sites_fn ON op_sites_v1(fn);
