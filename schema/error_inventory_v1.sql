-- Partial lexical/call inventory only; never a proof or runtime record.
CREATE TABLE IF NOT EXISTS error_inventory_v1 (
  unit_id INTEGER PRIMARY KEY REFERENCES units(id) ON DELETE CASCADE,
  fact_generation INTEGER NOT NULL CHECK(fact_generation >= 0),
  unit_generation INTEGER NOT NULL CHECK(unit_generation >= 0),
  fact_sha256 TEXT NOT NULL CHECK(length(fact_sha256) = 64),
  refresh_identity TEXT,
  profile TEXT NOT NULL CHECK(profile IN ('STRICT','COMPATIBILITY')),
  graph_sha256 TEXT NOT NULL CHECK(length(graph_sha256) = 64),
  sites_wire BLOB NOT NULL CHECK(typeof(sites_wire) = 'blob' AND length(sites_wire) <= 3145728),
  calls_wire BLOB NOT NULL CHECK(typeof(calls_wire) = 'blob' AND length(calls_wire) <= 524288)
);

-- Snapshot-local, partial entry-rooted graphs; one per declaration and boundary.
CREATE TABLE IF NOT EXISTS error_path_inventory_v1 (
  unit_id INTEGER NOT NULL REFERENCES error_inventory_v1(unit_id) ON DELETE CASCADE,
  module_id INTEGER NOT NULL CHECK(module_id BETWEEN 0 AND 4095),
  declaration_id INTEGER NOT NULL CHECK(declaration_id BETWEEN 0 AND 4095),
  boundary TEXT NOT NULL CHECK(boundary IN ('CALLABLE','CLOSED')),
  graph_sha256 TEXT NOT NULL CHECK(length(graph_sha256)=64),
  wire_sha256 TEXT NOT NULL CHECK(length(wire_sha256)=64),
  wire BLOB NOT NULL CHECK(typeof(wire)='blob' AND length(wire)<=524288),
  PRIMARY KEY(unit_id,module_id,declaration_id,boundary)
);

-- Derived obligation annotations: one per exact parent path key.
-- Parent byte replacement must delete this child in the same transaction;
-- parent removal cascades. Readback also checks both digests.
CREATE TABLE IF NOT EXISTS error_obligation_inventory_v1 (
  unit_id INTEGER NOT NULL,
  module_id INTEGER NOT NULL CHECK(module_id BETWEEN 0 AND 4095),
  declaration_id INTEGER NOT NULL CHECK(declaration_id BETWEEN 0 AND 4095),
  boundary TEXT NOT NULL CHECK(boundary IN ('CALLABLE','CLOSED')),
  path_sha256 TEXT NOT NULL CHECK(length(path_sha256)=64),
  wire_sha256 TEXT NOT NULL CHECK(length(wire_sha256)=64),
  wire BLOB NOT NULL CHECK(typeof(wire)='blob' AND length(wire)<=65536),
  PRIMARY KEY(unit_id,module_id,declaration_id,boundary),
  FOREIGN KEY(unit_id,module_id,declaration_id,boundary)
    REFERENCES error_path_inventory_v1(unit_id,module_id,declaration_id,boundary)
    ON DELETE CASCADE
);

-- Exactly one partial obligation attachment per declaration/boundary path.
CREATE TABLE IF NOT EXISTS error_path_obligation_v1 (
  unit_id INTEGER NOT NULL,
  module_id INTEGER NOT NULL,
  declaration_id INTEGER NOT NULL,
  boundary TEXT NOT NULL,
  path_sha256 TEXT NOT NULL CHECK(length(path_sha256)=64),
  obligation_sha256 TEXT NOT NULL CHECK(length(obligation_sha256)=64),
  wire BLOB NOT NULL CHECK(typeof(wire)='blob' AND length(wire)<=65536),
  PRIMARY KEY(unit_id,module_id,declaration_id,boundary),
  FOREIGN KEY(unit_id,module_id,declaration_id,boundary)
    REFERENCES error_path_inventory_v1(unit_id,module_id,declaration_id,boundary) ON DELETE CASCADE
);
-- A same-key parent rewrite must never revive a prior attachment (A -> B -> A).
CREATE TRIGGER IF NOT EXISTS error_path_obligation_invalidate_v1
AFTER UPDATE OF wire_sha256,graph_sha256,wire ON error_path_inventory_v1
WHEN OLD.wire_sha256 IS NOT NEW.wire_sha256
  OR OLD.graph_sha256 IS NOT NEW.graph_sha256 OR OLD.wire IS NOT NEW.wire
BEGIN
  DELETE FROM error_path_obligation_v1
  WHERE unit_id=OLD.unit_id AND module_id=OLD.module_id
    AND declaration_id=OLD.declaration_id AND boundary=OLD.boundary;
END;

-- Independently enforce the same invalidation for the sparse format.
-- A separate trigger upgrades existing databases without replacing the
-- previously installed dense trigger (CREATE IF NOT EXISTS is additive).
CREATE TRIGGER IF NOT EXISTS error_sparse_obligation_invalidate_v1
AFTER UPDATE OF wire_sha256,graph_sha256,wire ON error_path_inventory_v1
WHEN OLD.wire_sha256 IS NOT NEW.wire_sha256
  OR OLD.graph_sha256 IS NOT NEW.graph_sha256 OR OLD.wire IS NOT NEW.wire
BEGIN
  DELETE FROM error_obligation_inventory_v1
  WHERE unit_id=OLD.unit_id AND module_id=OLD.module_id
    AND declaration_id=OLD.declaration_id AND boundary=OLD.boundary;
END;

-- Bind every derived path to the full graph publication identity. Cascading
-- deletion also removes both obligation formats. Additive for existing DBs.
CREATE TRIGGER IF NOT EXISTS error_graph_path_invalidate_v1
AFTER UPDATE OF fact_generation,unit_generation,fact_sha256,refresh_identity,
  profile,graph_sha256,sites_wire,calls_wire ON error_inventory_v1
WHEN OLD.fact_generation IS NOT NEW.fact_generation
  OR OLD.unit_generation IS NOT NEW.unit_generation
  OR OLD.fact_sha256 IS NOT NEW.fact_sha256
  OR OLD.refresh_identity IS NOT NEW.refresh_identity
  OR OLD.profile IS NOT NEW.profile
  OR OLD.graph_sha256 IS NOT NEW.graph_sha256
  OR OLD.sites_wire IS NOT NEW.sites_wire
  OR OLD.calls_wire IS NOT NEW.calls_wire
BEGIN
  DELETE FROM error_path_inventory_v1 WHERE unit_id=OLD.unit_id;
END;
