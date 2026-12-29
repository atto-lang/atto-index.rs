-- Experimental HTAP reference-count rollup. Not installed by Store::open.
-- Execute inside a caller-owned IMMEDIATE transaction with foreign_keys=ON.
-- Fresh schema only: any error must roll back the entire installation.
CREATE TABLE htap_ref_counts (
  kind TEXT NOT NULL CHECK(kind IN ('binding','field','function')),
  target TEXT NOT NULL,
  n INTEGER NOT NULL CHECK(typeof(n)='integer' AND n>0),
  PRIMARY KEY(kind,target)
) WITHOUT ROWID;
INSERT INTO htap_ref_counts(kind,target,n)
  SELECT 'binding',binding,count(*) FROM refs GROUP BY binding;
CREATE TRIGGER htap_refs_insert AFTER INSERT ON refs BEGIN
  INSERT INTO htap_ref_counts(kind,target,n) VALUES('binding',NEW.binding,1)
    ON CONFLICT(kind,target) DO UPDATE SET n=n+1;
END;
CREATE TRIGGER htap_refs_delete AFTER DELETE ON refs BEGIN
  SELECT RAISE(ABORT,'HTAP reference count missing') WHERE NOT EXISTS
    (SELECT 1 FROM htap_ref_counts WHERE kind='binding' AND target=OLD.binding);
  DELETE FROM htap_ref_counts WHERE kind='binding' AND target=OLD.binding AND n=1;
  UPDATE htap_ref_counts SET n=n-1 WHERE kind='binding' AND target=OLD.binding AND n>1;
END;
CREATE TRIGGER htap_refs_update AFTER UPDATE OF binding ON refs
WHEN OLD.binding IS NOT NEW.binding BEGIN
  SELECT RAISE(ABORT,'HTAP reference count missing') WHERE NOT EXISTS
    (SELECT 1 FROM htap_ref_counts WHERE kind='binding' AND target=OLD.binding);
  DELETE FROM htap_ref_counts WHERE kind='binding' AND target=OLD.binding AND n=1;
  UPDATE htap_ref_counts SET n=n-1 WHERE kind='binding' AND target=OLD.binding AND n>1;
  INSERT INTO htap_ref_counts(kind,target,n) VALUES('binding',NEW.binding,1)
    ON CONFLICT(kind,target) DO UPDATE SET n=n+1;
END;
INSERT INTO htap_ref_counts(kind,target,n)
  SELECT 'field',field,count(*) FROM field_refs GROUP BY field;
CREATE TRIGGER htap_field_refs_insert AFTER INSERT ON field_refs BEGIN
  INSERT INTO htap_ref_counts(kind,target,n) VALUES('field',NEW.field,1)
    ON CONFLICT(kind,target) DO UPDATE SET n=n+1;
END;
CREATE TRIGGER htap_field_refs_delete AFTER DELETE ON field_refs BEGIN
  SELECT RAISE(ABORT,'HTAP reference count missing') WHERE NOT EXISTS
    (SELECT 1 FROM htap_ref_counts WHERE kind='field' AND target=OLD.field);
  DELETE FROM htap_ref_counts WHERE kind='field' AND target=OLD.field AND n=1;
  UPDATE htap_ref_counts SET n=n-1 WHERE kind='field' AND target=OLD.field AND n>1;
END;
CREATE TRIGGER htap_field_refs_update AFTER UPDATE OF field ON field_refs
WHEN OLD.field IS NOT NEW.field BEGIN
  SELECT RAISE(ABORT,'HTAP reference count missing') WHERE NOT EXISTS
    (SELECT 1 FROM htap_ref_counts WHERE kind='field' AND target=OLD.field);
  DELETE FROM htap_ref_counts WHERE kind='field' AND target=OLD.field AND n=1;
  UPDATE htap_ref_counts SET n=n-1 WHERE kind='field' AND target=OLD.field AND n>1;
  INSERT INTO htap_ref_counts(kind,target,n) VALUES('field',NEW.field,1)
    ON CONFLICT(kind,target) DO UPDATE SET n=n+1;
END;
INSERT INTO htap_ref_counts(kind,target,n)
  SELECT 'function',callee,count(*) FROM calls GROUP BY callee;
CREATE TRIGGER htap_calls_insert AFTER INSERT ON calls BEGIN
  INSERT INTO htap_ref_counts(kind,target,n) VALUES('function',NEW.callee,1)
    ON CONFLICT(kind,target) DO UPDATE SET n=n+1;
END;
CREATE TRIGGER htap_calls_delete AFTER DELETE ON calls BEGIN
  SELECT RAISE(ABORT,'HTAP reference count missing') WHERE NOT EXISTS
    (SELECT 1 FROM htap_ref_counts WHERE kind='function' AND target=OLD.callee);
  DELETE FROM htap_ref_counts WHERE kind='function' AND target=OLD.callee AND n=1;
  UPDATE htap_ref_counts SET n=n-1 WHERE kind='function' AND target=OLD.callee AND n>1;
END;
CREATE TRIGGER htap_calls_update AFTER UPDATE OF callee ON calls
WHEN OLD.callee IS NOT NEW.callee BEGIN
  SELECT RAISE(ABORT,'HTAP reference count missing') WHERE NOT EXISTS
    (SELECT 1 FROM htap_ref_counts WHERE kind='function' AND target=OLD.callee);
  DELETE FROM htap_ref_counts WHERE kind='function' AND target=OLD.callee AND n=1;
  UPDATE htap_ref_counts SET n=n-1 WHERE kind='function' AND target=OLD.callee AND n>1;
  INSERT INTO htap_ref_counts(kind,target,n) VALUES('function',NEW.callee,1)
    ON CONFLICT(kind,target) DO UPDATE SET n=n+1;
END;
