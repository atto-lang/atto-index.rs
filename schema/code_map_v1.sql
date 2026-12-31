-- Code map v1: a derived, rebuildable layer over units.source. Rows are
-- LEXICAL evidence and exist for every indexed file, including files the
-- compiler rejected. They are never joined into a fact table.
CREATE TABLE IF NOT EXISTS code_scans_v1 (
  unit_id INTEGER PRIMARY KEY REFERENCES units(id) ON DELETE CASCADE,
  extractor INTEGER NOT NULL,
  is_test INTEGER NOT NULL CHECK(is_test IN (0,1)),
  problem TEXT
);
CREATE TABLE IF NOT EXISTS code_symbols_v1 (
  id INTEGER PRIMARY KEY,
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL, parent INTEGER,
  kind TEXT NOT NULL, name TEXT NOT NULL, qname TEXT NOT NULL, visibility TEXT NOT NULL,
  signature TEXT NOT NULL, doc TEXT NOT NULL,
  line INTEGER NOT NULL, col INTEGER NOT NULL, end_line INTEGER NOT NULL,
  UNIQUE(unit_id, ordinal)
);
CREATE INDEX IF NOT EXISTS ix_code_symbols_name ON code_symbols_v1(name);
-- Imports (target = module path as written) and extends/implements clauses.
CREATE TABLE IF NOT EXISTS code_links_v1 (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  ordinal INTEGER, rel TEXT NOT NULL, target TEXT NOT NULL, names TEXT NOT NULL, line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_code_links_unit ON code_links_v1(unit_id);
CREATE INDEX IF NOT EXISTS ix_code_links_target ON code_links_v1(target);
-- Names used inside a declaration, one row per (declaration, name, kind).
CREATE TABLE IF NOT EXISTS code_uses_v1 (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  ordinal INTEGER, name TEXT NOT NULL, kind TEXT NOT NULL, n INTEGER NOT NULL, line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_code_uses_unit ON code_uses_v1(unit_id);
CREATE INDEX IF NOT EXISTS ix_code_uses_name ON code_uses_v1(name);
-- rowid = code_symbols_v1.id
CREATE VIRTUAL TABLE IF NOT EXISTS code_names_v1 USING fts5(
  words, signature, doc, content='', contentless_delete=1, tokenize='porter unicode61');
-- rowid = units.id; trigrams narrow a search to files, units.source verifies it
CREATE VIRTUAL TABLE IF NOT EXISTS code_text_v1 USING fts5(
  source, content='', contentless_delete=1, detail=none, tokenize='trigram');
CREATE TRIGGER IF NOT EXISTS code_names_v1_drop AFTER DELETE ON code_symbols_v1 BEGIN
  DELETE FROM code_names_v1 WHERE rowid=old.id;
END;
CREATE TRIGGER IF NOT EXISTS code_text_v1_drop AFTER DELETE ON code_scans_v1 BEGIN
  DELETE FROM code_text_v1 WHERE rowid=old.unit_id;
END;
