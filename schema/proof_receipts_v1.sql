CREATE TABLE IF NOT EXISTS proof_receipts_v1 (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=64 AND id NOT GLOB '*[^0-9a-f]*'),
    claim TEXT NOT NULL CHECK(length(claim) BETWEEN 1 AND 512),
    outcome TEXT NOT NULL CHECK(outcome IN ('UNSAT','SAT','UNKNOWN','NOT_EXECUTED'))
);
CREATE TABLE IF NOT EXISTS proof_receipt_inputs_v1 (
    receipt_id TEXT NOT NULL REFERENCES proof_receipts_v1(id),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 256),
    digest TEXT NOT NULL CHECK(length(digest)=64 AND digest NOT GLOB '*[^0-9a-f]*'),
    PRIMARY KEY(receipt_id,name)
);
CREATE INDEX IF NOT EXISTS ix_proof_receipts_claim_v1 ON proof_receipts_v1(claim,id);
CREATE INDEX IF NOT EXISTS ix_proof_receipt_inputs_name_v1 ON proof_receipt_inputs_v1(name,receipt_id);
