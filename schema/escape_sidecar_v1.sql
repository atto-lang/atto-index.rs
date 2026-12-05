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

-- A unit source identity or compiler fact receipt may be changed by refresh
-- paths that do not update the global generation row. Metadata-only size/mtime
-- touches are excluded because they do not alter the analyzed source or facts.
CREATE TRIGGER IF NOT EXISTS escape_invalidate_unit_insert_v1
AFTER INSERT ON units BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_unit_delete_v1
AFTER DELETE ON units BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_unit_identity_update_v1
AFTER UPDATE OF path,sha256,compiler,compiler_version,compiler_git_sha,schema,outcome,source,generation ON units
WHEN OLD.path<>NEW.path OR OLD.sha256<>NEW.sha256 OR OLD.compiler<>NEW.compiler
 OR OLD.compiler_version<>NEW.compiler_version OR OLD.compiler_git_sha IS NOT NEW.compiler_git_sha
 OR OLD.schema<>NEW.schema OR OLD.outcome<>NEW.outcome OR OLD.source IS NOT NEW.source
 OR OLD.generation<>NEW.generation
BEGIN DELETE FROM escape_sidecar_v1; END;

CREATE TRIGGER IF NOT EXISTS escape_invalidate_fact_receipt_insert_v1
AFTER INSERT ON unit_fact_receipts BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_fact_receipt_update_v1
AFTER UPDATE OF unit_id,fact_sha256 ON unit_fact_receipts
WHEN OLD.unit_id<>NEW.unit_id OR OLD.fact_sha256<>NEW.fact_sha256
BEGIN DELETE FROM escape_sidecar_v1; END;
CREATE TRIGGER IF NOT EXISTS escape_invalidate_fact_receipt_delete_v1
AFTER DELETE ON unit_fact_receipts BEGIN DELETE FROM escape_sidecar_v1; END;
