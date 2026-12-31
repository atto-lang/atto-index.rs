-- A database-local incarnation fence for the legacy error_inventory_v1 table.
-- Runs inside the store migration transaction, so it must not open its own.
-- Database copies/restores can preserve the identity; this is not an anti-rollback service.
CREATE TABLE IF NOT EXISTS error_inventory_clock_v1 (
  singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
  instance TEXT NOT NULL CHECK(length(instance)=32 AND instance NOT GLOB '*[^0-9a-f]*'),
  last_epoch INTEGER NOT NULL CHECK(typeof(last_epoch)='integer' AND last_epoch>=0)
);
CREATE TABLE IF NOT EXISTS error_inventory_fence_v1 (
  unit_id INTEGER PRIMARY KEY REFERENCES error_inventory_v1(unit_id) ON DELETE CASCADE,
  epoch INTEGER NOT NULL CHECK(typeof(epoch)='integer' AND epoch>=0)
);
-- Only the initial migration backfills preexisting inventories. Later opens
-- never silently repair a missing fence. No pre-migration epoch was issued.
INSERT INTO error_inventory_fence_v1(unit_id,epoch)
SELECT unit_id,0 FROM error_inventory_v1
WHERE NOT EXISTS(SELECT 1 FROM error_inventory_clock_v1 WHERE singleton=1);
INSERT OR IGNORE INTO error_inventory_clock_v1(singleton,instance,last_epoch)
VALUES(1,lower(hex(randomblob(16))),0);
CREATE TRIGGER IF NOT EXISTS error_inventory_epoch_insert_v1
AFTER INSERT ON error_inventory_v1 BEGIN
  UPDATE error_inventory_clock_v1 SET last_epoch=last_epoch+1
    WHERE singleton=1 AND last_epoch<9223372036854775807;
  SELECT CASE WHEN changes()!=1 THEN RAISE(ABORT,'inventory epoch unavailable') END;
  INSERT INTO error_inventory_fence_v1(unit_id,epoch)
    SELECT NEW.unit_id,last_epoch FROM error_inventory_clock_v1 WHERE singleton=1;
END;
CREATE TRIGGER IF NOT EXISTS error_inventory_epoch_update_v1
AFTER UPDATE ON error_inventory_v1 BEGIN
  UPDATE error_inventory_clock_v1 SET last_epoch=last_epoch+1
    WHERE singleton=1 AND last_epoch<9223372036854775807;
  SELECT CASE WHEN changes()!=1 THEN RAISE(ABORT,'inventory epoch unavailable') END;
  INSERT INTO error_inventory_fence_v1(unit_id,epoch)
    SELECT NEW.unit_id,last_epoch FROM error_inventory_clock_v1 WHERE singleton=1
    ON CONFLICT(unit_id) DO UPDATE SET epoch=excluded.epoch;
END;
