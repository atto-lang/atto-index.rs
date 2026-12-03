# Escape analysis v1 (candidate)

Language target: [atto-spec #485](https://github.com/atto-lang/atto-spec/pull/485). This PR adds a bounded Rust reference solver, not an integrated index operation. Its input is a checked, region-relative retention graph. All node kinds share propagation; extraction and type/ownership rules differ. Empty or incomplete facts are not proofs. Unknown on any node conservatively taints the whole graph in this first model; refinement requires completeness evidence.

## Proposed integration

A separately versioned facts extension (do not silently change facts-v1) must include unit/function fingerprint, checked value/site/place IDs, region identity, node kind, capture mode, retaining edge with source and cause, escape sinks, explicit coverage/gaps, exact dependency summaries and compiler-emitted placement decisions. Distinguish backing storage, owned moves, inline scalar copies and loans. Validate referential integrity and limits transactionally; stale/missing summaries invalidate reverse dependents, including callers and closure factories. Query one snapshot; no runtime/JIT dependency.

Proposed commands (NOT IMPLEMENTED):
- `atto index escape TARGET`: possible destinations, uncertainty, reasons, source locations, region and captures.
- `atto index escape-paths TARGET`: bounded retaining witness paths, truncation explicit.
- `atto index captures CLOSURE`: captures and checked mode, retention dependencies and provenance.
- `atto index allocations FUNCTION`: compiler-reported placement vs candidates, proof/observed evidence separate.

Expose corresponding typed MCP and AQL operations; never authorize optimization based on a host-only graph. NO_ESCAPE requires independently checked coverage and exact dependency provenance; a static may result is not PROVEN. A returned reference-free inline struct does not imply a heap allocation. Closure escape does not imply permission to transport callable values across actors. Live-across-suspension requires the applicable continuation lifetime even if no caller escape.

## Verification

Reference tests: all 512 three-node graphs × 64 pairs of seed masks (32,768 combinations), cycle handling, transitive closure/struct/class retention, partial graph and invalid endpoints. Authored, NOT_EXECUTED. Follow-up: field-sensitive typed extraction, recursive call summaries, freshness, DB/CLI/MCP/AQL, shared conformance and real compiler outputs. Compare optimized/unoptimized guests and allocation counts; exact-head CI receipts for each backend. Related index #121 exceptional control-flow and #122 agent profile, #96 affine ownership model are complementary; inspect their diffs before integration. No schema or runtime changes in this reference slice.
