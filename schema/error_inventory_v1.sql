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
