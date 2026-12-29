CREATE TABLE IF NOT EXISTS dep_snapshot_v1 (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  fact_generation INTEGER NOT NULL CHECK(fact_generation>=0),
  config_sha256 TEXT NOT NULL,
  facts_sha256 TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dep_declaration_v1 (
  id TEXT PRIMARY KEY NOT NULL,
  interface_sha256 TEXT NOT NULL,
  implementation_sha256 TEXT NOT NULL,
  analysis_sha256 TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dep_consumed_v1 (
  owner TEXT NOT NULL REFERENCES dep_declaration_v1(id) ON DELETE CASCADE,
  target TEXT NOT NULL REFERENCES dep_declaration_v1(id) DEFERRABLE INITIALLY DEFERRED,
  dimension TEXT NOT NULL CHECK(dimension IN ('interface','implementation','analysis')),
  consumed_sha256 TEXT NOT NULL,
  PRIMARY KEY(owner,target,dimension)
);
CREATE INDEX IF NOT EXISTS ix_dep_reverse_v1 ON dep_consumed_v1(target,dimension);
