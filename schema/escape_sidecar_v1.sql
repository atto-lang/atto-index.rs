-- Proposed asserted escape graph sidecars, bound to exact fact generation.
CREATE TABLE IF NOT EXISTS escape_sidecar_v1 (
  owner TEXT PRIMARY KEY NOT NULL,
  generation INTEGER NOT NULL CHECK(generation >= 0),
  payload TEXT NOT NULL CHECK(length(CAST(payload AS BLOB)) <= 16777216)
);
