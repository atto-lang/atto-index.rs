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
