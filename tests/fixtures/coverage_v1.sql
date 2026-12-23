CREATE TABLE IF NOT EXISTS cov_schema(singleton INTEGER PRIMARY KEY CHECK(singleton=1), version INTEGER NOT NULL);
INSERT OR IGNORE INTO cov_schema VALUES (1,1);
CREATE TABLE IF NOT EXISTS cov_maps(
 map_id TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL,
 backend TEXT NOT NULL, target TEXT NOT NULL, source_tree TEXT NOT NULL,
 site_count INTEGER NOT NULL CHECK(site_count>0)
);
CREATE TABLE IF NOT EXISTS cov_sites(
 map_id TEXT NOT NULL REFERENCES cov_maps(map_id), ordinal INTEGER NOT NULL CHECK(ordinal>=0),
 semantic_id TEXT NOT NULL, kind TEXT NOT NULL, symbol TEXT NOT NULL, file TEXT NOT NULL,
 line INTEGER NOT NULL CHECK(line>0), column_no INTEGER NOT NULL CHECK(column_no>0),
 PRIMARY KEY(map_id,ordinal), UNIQUE(map_id,semantic_id)
);
CREATE TABLE IF NOT EXISTS cov_runs(
 run_id TEXT PRIMARY KEY NOT NULL, map_id TEXT NOT NULL REFERENCES cov_maps(map_id),
 test_id TEXT NOT NULL, complete INTEGER NOT NULL CHECK(complete IN (0,1)),
 passed INTEGER NOT NULL CHECK(passed IN (0,1)), lost_events TEXT NOT NULL,
 fingerprint TEXT NOT NULL, UNIQUE(run_id,map_id)
);
CREATE TABLE IF NOT EXISTS cov_hits(
 run_id TEXT NOT NULL, map_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
 count INTEGER NOT NULL CHECK(count BETWEEN 1 AND 4294967295),
 PRIMARY KEY(run_id,map_id,ordinal),
 FOREIGN KEY(run_id,map_id) REFERENCES cov_runs(run_id,map_id),
 FOREIGN KEY(map_id,ordinal) REFERENCES cov_sites(map_id,ordinal)
);
CREATE INDEX IF NOT EXISTS cov_hits_site ON cov_hits(map_id,ordinal,run_id);
CREATE INDEX IF NOT EXISTS cov_runs_map ON cov_runs(map_id,complete,passed);
CREATE VIEW IF NOT EXISTS cov_eligible_hits AS
 SELECT h.map_id,h.ordinal,h.count,r.test_id,r.run_id
 FROM cov_hits h JOIN cov_runs r ON r.run_id=h.run_id AND r.map_id=h.map_id
 WHERE r.complete=1 AND r.passed=1 AND r.lost_events='0' AND h.count<4294967295;

-- Public read contract for AttoIndex; map payload contains optional manifest binding.
CREATE VIEW IF NOT EXISTS cov_index_maps_v1 AS
 SELECT map_id,backend,target,source_tree,site_count,
 json_extract(payload,'$.build.static_manifest_sha256') AS static_manifest_sha256
 FROM cov_maps;
CREATE VIEW IF NOT EXISTS cov_index_sites_v1 AS
 SELECT s.map_id,s.ordinal,s.semantic_id,s.kind,s.symbol,s.file,s.line,s.column_no,
 EXISTS(SELECT 1 FROM cov_eligible_hits h WHERE h.map_id=s.map_id AND h.ordinal=s.ordinal) AS covered
 FROM cov_sites s;

-- Additive v1 contract evidence. An assertion cannot exist without a hit in
-- the same exact run/map/site; independent policy names the expected contract.
CREATE TABLE IF NOT EXISTS cov_assertions(
 run_id TEXT NOT NULL, map_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
 contract_id TEXT NOT NULL CHECK(length(contract_id)>0),
 passed INTEGER NOT NULL CHECK(passed IN (0,1)),
 PRIMARY KEY(run_id,map_id,ordinal,contract_id),
 FOREIGN KEY(run_id,map_id,ordinal) REFERENCES cov_hits(run_id,map_id,ordinal)
);
CREATE INDEX IF NOT EXISTS cov_assertions_site ON cov_assertions(map_id,ordinal,contract_id,run_id);
CREATE VIEW IF NOT EXISTS cov_index_assertions_v1 AS
 SELECT a.map_id,a.ordinal,a.contract_id,h.test_id,h.run_id
 FROM cov_assertions a JOIN cov_eligible_hits h
 ON h.map_id=a.map_id AND h.ordinal=a.ordinal AND h.run_id=a.run_id
 WHERE a.passed=1
 AND NOT EXISTS(SELECT 1 FROM cov_assertions bad WHERE bad.run_id=a.run_id AND bad.map_id=a.map_id AND bad.passed=0);
