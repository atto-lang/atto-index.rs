CREATE TABLE IF NOT EXISTS meta (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  schema_version INTEGER NOT NULL,
  config TEXT NOT NULL,
  generation INTEGER NOT NULL CHECK(generation>=0)
);
CREATE TABLE IF NOT EXISTS units (
  id TEXT PRIMARY KEY NOT NULL,
  fingerprint TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dependencies (
  owner TEXT NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  target TEXT NOT NULL REFERENCES units(id) DEFERRABLE INITIALLY DEFERRED,
  fingerprint TEXT NOT NULL,
  PRIMARY KEY(owner,target)
);
CREATE INDEX IF NOT EXISTS dep_reverse ON dependencies(target);
CREATE TABLE IF NOT EXISTS nodes (
  id TEXT PRIMARY KEY NOT NULL,
  owner TEXT NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  evidence TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS node_owner ON nodes(owner);
CREATE INDEX IF NOT EXISTS node_name ON nodes(name);
CREATE TABLE IF NOT EXISTS edges (
  owner TEXT NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  source TEXT NOT NULL REFERENCES nodes(id) DEFERRABLE INITIALLY DEFERRED,
  target TEXT NOT NULL REFERENCES nodes(id) DEFERRABLE INITIALLY DEFERRED,
  kind TEXT NOT NULL,
  certainty TEXT NOT NULL CHECK(certainty IN ('EXACT','MAY','MUST','PROVEN','OBSERVED','HEURISTIC','UNKNOWN')),
  evidence TEXT NOT NULL,
  PRIMARY KEY(owner,source,target,kind,certainty,evidence)
);
CREATE INDEX IF NOT EXISTS edge_forward ON edges(source,kind,target);
CREATE INDEX IF NOT EXISTS edge_reverse ON edges(target,kind,source);
