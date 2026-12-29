# Draft: Extend incremental indexing with performance evidence

Build on #39 function-granular retention and #130 differential publication rollback. Do not introduce another index engine. Compare clean and incremental indexes using canonical source IDs and ordered fact hashes after leaf edits, signature edits, file deletion, rename and interrupted publication. Include absent dependencies, source revision and compiler-fact provenance. Count recomputed functions, cache reuse and peak RSS, and test deterministic bounded parallel extraction. Benchmark cold index and edit-to-query latency under 2-core limits. Proposed Tree-sitter syntax facts must not masquerade as typed semantic facts. Acceptance requires clean equivalence and rollback tests before timings.

## Dependencies and gates
See [benchmark protocol](https://github.com/atto-lang/atto-benchmarks/pull/16), [syntax agreement](https://github.com/atto-lang/atto-spec/pull/522) and [evidence admission](https://github.com/atto-lang/atto-platform-conformance/pull/1264). Reconcile existing Atto and legacy work before coding. Exact-head execution required; this is a draft design, not tested support.
