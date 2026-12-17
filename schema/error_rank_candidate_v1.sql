-- Storage only: a candidate is never compiler evidence or proof authority.
-- Tokens identify committed obligation incarnations within this database.
-- Requires foreign_keys=ON. Never publish an epoch before commit.
CREATE TABLE IF NOT EXISTS error_rank_epoch_v1 (
  epoch INTEGER PRIMARY KEY AUTOINCREMENT CHECK(epoch > 0),
  unit_id INTEGER NOT NULL,
  module_id INTEGER NOT NULL,
  declaration_id INTEGER NOT NULL,
  boundary TEXT NOT NULL,
  UNIQUE(unit_id,module_id,declaration_id,boundary),
  FOREIGN KEY(unit_id,module_id,declaration_id,boundary)
    REFERENCES error_path_obligation_v1(unit_id,module_id,declaration_id,boundary) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS error_rank_candidate_v1 (
  epoch INTEGER PRIMARY KEY REFERENCES error_rank_epoch_v1(epoch) ON DELETE CASCADE,
  mir_sha256 TEXT NOT NULL CHECK(length(mir_sha256)=64 AND mir_sha256 NOT GLOB '*[^0-9a-f]*'),
  candidate_sha256 TEXT NOT NULL CHECK(length(candidate_sha256)=64 AND candidate_sha256 NOT GLOB '*[^0-9a-f]*'),
  wire BLOB NOT NULL CHECK(typeof(wire)='blob' AND length(wire) BETWEEN 1 AND 65536),
  status TEXT NOT NULL DEFAULT 'UNVERIFIED' CHECK(status='UNVERIFIED')
);
CREATE TRIGGER IF NOT EXISTS error_rank_epoch_insert_v1
AFTER INSERT ON error_path_obligation_v1
BEGIN
  INSERT INTO error_rank_epoch_v1(unit_id,module_id,declaration_id,boundary)
  VALUES(NEW.unit_id,NEW.module_id,NEW.declaration_id,NEW.boundary);
END;
CREATE TRIGGER IF NOT EXISTS error_rank_epoch_replace_v1
AFTER UPDATE OF path_sha256,obligation_sha256,wire ON error_path_obligation_v1
WHEN OLD.path_sha256 IS NOT NEW.path_sha256
  OR OLD.obligation_sha256 IS NOT NEW.obligation_sha256 OR OLD.wire IS NOT NEW.wire
BEGIN
  DELETE FROM error_rank_epoch_v1 WHERE unit_id=OLD.unit_id AND module_id=OLD.module_id
    AND declaration_id=OLD.declaration_id AND boundary=OLD.boundary;
  INSERT INTO error_rank_epoch_v1(unit_id,module_id,declaration_id,boundary)
  VALUES(NEW.unit_id,NEW.module_id,NEW.declaration_id,NEW.boundary);
END;
-- Backfill old databases; idempotent. No candidate is synthesized.
INSERT INTO error_rank_epoch_v1(unit_id,module_id,declaration_id,boundary)
SELECT o.unit_id,o.module_id,o.declaration_id,o.boundary FROM error_path_obligation_v1 o
WHERE NOT EXISTS (SELECT 1 FROM error_rank_epoch_v1 e WHERE e.unit_id=o.unit_id
  AND e.module_id=o.module_id AND e.declaration_id=o.declaration_id AND e.boundary=o.boundary);
