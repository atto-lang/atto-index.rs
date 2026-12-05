-- Proposed asserted escape graph sidecars, bound to exact fact generation.
CREATE TABLE IF NOT EXISTS escape_sidecar_v1 (
  owner TEXT PRIMARY KEY NOT NULL,
  generation INTEGER NOT NULL CHECK(generation >= 0),
  payload TEXT NOT NULL CHECK(length(CAST(payload AS BLOB)) <= 16777216)
);

-- Escape graphs are derived from fact/dependency snapshots. Invalidate them
-- in the same transaction as any identity change; queries still revalidate.
CREATE TRIGGER IF NOT EXISTS escape_invalidate_generation_v1
AFTER UPDATE OF value ON meta
WHEN OLD.key='generation' AND NEW.key='generation' AND OLD.value<>NEW.value
BEGIN DELETE FROM escape_sidecar_v1; END;

CREATE TRIGGER IF NOT EXISTS escape_invalidate_refresh_identity_v1
AFTER UPDATE OF value ON meta
WHEN OLD.key='refresh_identity_v1' AND NEW.key='refresh_identity_v1' AND OLD.value<>NEW.value
BEGIN DELETE FROM escape_sidecar_v1; END;

CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_snapshot_insert_v1
AFTER INSERT ON dep_snapshot_v1 BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_snapshot_update_v1
AFTER UPDATE ON dep_snapshot_v1 BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_snapshot_delete_v1
AFTER DELETE ON dep_snapshot_v1 BEGIN DELETE FROM escape_sidecar_v1; END;

CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_declaration_insert_v1
AFTER INSERT ON dep_declaration_v1 BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_declaration_update_v1
AFTER UPDATE ON dep_declaration_v1 BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_declaration_delete_v1
AFTER DELETE ON dep_declaration_v1 BEGIN DELETE FROM escape_sidecar_v1; END;

CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_consumed_insert_v1
AFTER INSERT ON dep_consumed_v1 BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_consumed_update_v1
AFTER UPDATE ON dep_consumed_v1 BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_dependency_consumed_delete_v1
AFTER DELETE ON dep_consumed_v1 BEGIN DELETE FROM escape_sidecar_v1; END;

CREATE TRIGGER IF NOT EXISTS escape_invalidate_refresh_identity_insert_v1
AFTER INSERT ON meta WHEN NEW.key='refresh_identity_v1'
BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_refresh_identity_delete_v1
AFTER DELETE ON meta WHEN OLD.key='refresh_identity_v1'
BEGIN DELETE FROM escape_sidecar_v1; END;

-- Keep migration additive: existing databases already have the v1 triggers.
-- INSERT also covers REPLACE even when recursive_triggers is disabled.
CREATE TRIGGER IF NOT EXISTS escape_invalidate_generation_insert_v1
AFTER INSERT ON meta WHEN NEW.key='generation'
BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_generation_delete_v1
AFTER DELETE ON meta WHEN OLD.key='generation'
BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_identity_key_change_v1
AFTER UPDATE OF key ON meta
WHEN OLD.key<>NEW.key AND (OLD.key IN ('generation','refresh_identity_v1')
 OR NEW.key IN ('generation','refresh_identity_v1'))
BEGIN DELETE FROM escape_sidecar_v1; END;
