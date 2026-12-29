# Vectors and JEV-style ranking

## Vectors (`src/vector.rs`)

The transactional SQLite store remains authoritative. `vectors` is a derived,
isolated similarity index: one row per function, keyed by qualified key,
cascading with its unit, rebuilt by `ingest`/`update` from the same facts.
Deleting all vector rows loses only similarity search.

Embeddings are deterministic, dependency-free hashed token embeddings
(unigrams + adjacent bigrams, SHA-256 bucketed, L2-normalized, dim 64 by
default, valid range 8..=1024). This is a lexical similarity signal, not a
learned semantic model and not evidence of correctness. A learned provider
can replace `embed_text` behind the same storage/search contract.

- `atto-index similar QUERY [LIMIT]` / `vector-search QUERY [LIMIT]` (CLI)
- `atto_index_similar` (MCP)
- Search is a bounded brute-force cosine scan (max 100k rows, limit 1..=100,
  zero-score hits omitted, deterministic key tie-break). Zero-norm or
  non-finite inputs score 0.0, never NaN.

## JEV-style ranking (`src/jev.rs`)

Lexical, vector and ontology ranks fuse by reciprocal-rank fusion in
fixed-point integer units (k=60, scale 1_000_000). A caller-selected trusted
local provider may rerank with judgments bound by SHA-256 digests to the
exact predicate, payload bytes, workspace, snapshot and provider profile.
Abstention is distinct from a zero score; reranking is opt-in; the whole
batch is validated before any provider call and the complete response is
validated before any ranking is returned. No network, credentials,
persistence or fact writes. `LiteralProvider` is a deterministic lexical
baseline for qualification only — not Jev, not a learned model.

Limits: 4096 candidates, 100 results, 64-item provider batches, 8 KiB
predicate, 64 KiB per payload, 1 MiB aggregate.
