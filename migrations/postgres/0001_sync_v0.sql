-- Prototype: explicit fresh install only. No runtime roles or deployment yet.
-- Application must verify manifest membership and enforce publication/CAS in
-- one transaction. Never run this automatically on ordinary local startup.
BEGIN;
CREATE SCHEMA atto_index_sync_v0;
CREATE TABLE atto_index_sync_v0.protocol (
    singleton boolean PRIMARY KEY CHECK (singleton),
    version integer NOT NULL CHECK (version = 0),
    instance_id uuid NOT NULL UNIQUE
);
-- Explicit initializer supplies an independently generated UUID.
CREATE TABLE atto_index_sync_v0.repositories (
    repo_id uuid PRIMARY KEY,
    revision bigint NOT NULL DEFAULT 0 CHECK (revision >= 0)
);
CREATE TABLE atto_index_sync_v0.bundles (
    repo_id uuid NOT NULL REFERENCES atto_index_sync_v0.repositories(repo_id),
    payload_hash bytea NOT NULL CHECK (octet_length(payload_hash) = 32),
    payload bytea NOT NULL CHECK (octet_length(payload) BETWEEN 1 AND 67108864),
    PRIMARY KEY (repo_id, payload_hash),
    CHECK (sha256(payload) = payload_hash)
);
CREATE TABLE atto_index_sync_v0.inputs (
    repo_id uuid NOT NULL,
    input_hash bytea NOT NULL CHECK (octet_length(input_hash) = 32),
    payload_hash bytea NOT NULL,
    PRIMARY KEY (repo_id, input_hash),
    UNIQUE (repo_id, input_hash, payload_hash),
    FOREIGN KEY (repo_id, payload_hash)
        REFERENCES atto_index_sync_v0.bundles(repo_id, payload_hash)
);
CREATE TABLE atto_index_sync_v0.snapshots (
    repo_id uuid NOT NULL REFERENCES atto_index_sync_v0.repositories(repo_id),
    snapshot_hash bytea NOT NULL CHECK (octet_length(snapshot_hash) = 32),
    manifest bytea NOT NULL CHECK (octet_length(manifest) BETWEEN 1 AND 67108864),
    PRIMARY KEY (repo_id, snapshot_hash),
    CHECK (sha256(manifest) = snapshot_hash)
);
CREATE TABLE atto_index_sync_v0.snapshot_units (
    repo_id uuid NOT NULL,
    snapshot_hash bytea NOT NULL,
    unit_path text NOT NULL CHECK (length(unit_path) > 0),
    input_hash bytea NOT NULL,
    payload_hash bytea NOT NULL,
    PRIMARY KEY (repo_id, snapshot_hash, unit_path),
    FOREIGN KEY (repo_id, snapshot_hash)
        REFERENCES atto_index_sync_v0.snapshots(repo_id, snapshot_hash),
    FOREIGN KEY (repo_id, input_hash, payload_hash)
        REFERENCES atto_index_sync_v0.inputs(repo_id, input_hash, payload_hash)
);
CREATE TABLE atto_index_sync_v0.publications (
    repo_id uuid NOT NULL,
    revision bigint NOT NULL CHECK (revision > 0),
    operation_id uuid NOT NULL,
    request_hash bytea NOT NULL CHECK (octet_length(request_hash) = 32),
    snapshot_hash bytea NOT NULL,
    ref_name text NOT NULL CHECK (length(ref_name) > 0),
    PRIMARY KEY (repo_id, revision),
    UNIQUE (repo_id, operation_id),
    UNIQUE (repo_id, revision, ref_name, snapshot_hash),
    FOREIGN KEY (repo_id, snapshot_hash)
        REFERENCES atto_index_sync_v0.snapshots(repo_id, snapshot_hash)
);
CREATE TABLE atto_index_sync_v0.refs (
    repo_id uuid NOT NULL,
    ref_name text NOT NULL,
    revision bigint NOT NULL,
    snapshot_hash bytea NOT NULL,
    PRIMARY KEY (repo_id, ref_name),
    FOREIGN KEY (repo_id, revision, ref_name, snapshot_hash)
        REFERENCES atto_index_sync_v0.publications(repo_id, revision, ref_name, snapshot_hash)
);
-- No public grants. Separate migration owner and sync writer/reader roles
-- must be designed and tested before this becomes usable by the adapter.
REVOKE ALL ON SCHEMA atto_index_sync_v0 FROM PUBLIC;
REVOKE ALL ON ALL TABLES IN SCHEMA atto_index_sync_v0 FROM PUBLIC;
COMMIT;
