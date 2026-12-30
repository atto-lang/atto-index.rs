-- Bounded independent function slots. No migration of unqualified v1 evidence.
-- Runs inside the store migration transaction, so it must not open its own.
-- Revision zero denotes absence at the exact unit incarnation and function.
CREATE TABLE IF NOT EXISTS checked_census_publication_v2 (
  unit_id INTEGER NOT NULL REFERENCES error_inventory_v1(unit_id) ON DELETE CASCADE,
  function_index INTEGER NOT NULL CHECK(typeof(function_index)='integer' AND function_index BETWEEN 0 AND 4294967295),
  instance TEXT NOT NULL CHECK(length(instance)=32 AND instance NOT GLOB '*[^0-9a-f]*'),
  epoch INTEGER NOT NULL CHECK(typeof(epoch)='integer' AND epoch>=0),
  revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision>0),
  guest_sha256 TEXT NOT NULL CHECK(length(guest_sha256)=64 AND guest_sha256 NOT GLOB '*[^0-9a-f]*'),
  wire BLOB NOT NULL CHECK(typeof(wire)='blob' AND length(wire) BETWEEN 1 AND 1048576),
  PRIMARY KEY(unit_id,function_index)
) WITHOUT ROWID;
-- No eviction: exhaustion cannot reset another function's revision.
CREATE TRIGGER IF NOT EXISTS checked_census_slot_limit_v2
BEFORE INSERT ON checked_census_publication_v2
WHEN NOT EXISTS(SELECT 1 FROM checked_census_publication_v2 WHERE unit_id=NEW.unit_id AND function_index=NEW.function_index)
 AND (SELECT count(*) FROM checked_census_publication_v2 WHERE unit_id=NEW.unit_id)>=64
BEGIN
  SELECT RAISE(ABORT,'census function slot limit');
END;
CREATE TRIGGER IF NOT EXISTS checked_census_invalidate_v2
AFTER UPDATE ON error_inventory_v1 BEGIN
  DELETE FROM checked_census_publication_v2 WHERE unit_id=OLD.unit_id;
END;
