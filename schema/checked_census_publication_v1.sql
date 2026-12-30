-- One diagnostic census per current unit incarnation. No deletion API or proof authority.
CREATE TABLE IF NOT EXISTS checked_census_publication_v1 (
  unit_id INTEGER PRIMARY KEY REFERENCES error_inventory_v1(unit_id) ON DELETE CASCADE,
  instance TEXT NOT NULL CHECK(length(instance)=32 AND instance NOT GLOB '*[^0-9a-f]*'),
  epoch INTEGER NOT NULL CHECK(typeof(epoch)='integer' AND epoch>=0),
  revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision>0),
  function_index INTEGER NOT NULL CHECK(typeof(function_index)='integer' AND function_index BETWEEN 0 AND 4294967295),
  guest_sha256 TEXT NOT NULL CHECK(length(guest_sha256)=64 AND guest_sha256 NOT GLOB '*[^0-9a-f]*'),
  wire BLOB NOT NULL CHECK(typeof(wire)='blob' AND length(wire) BETWEEN 1 AND 1048576)
);
-- Independent of epoch trigger ordering: every graph update removes the census.
CREATE TRIGGER IF NOT EXISTS checked_census_invalidate_v1
AFTER UPDATE ON error_inventory_v1 BEGIN
  DELETE FROM checked_census_publication_v1 WHERE unit_id=OLD.unit_id;
END;
