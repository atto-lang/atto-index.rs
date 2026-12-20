# SQLite-backed columnar semantic indexes v1 (proposal)

Status: design only; implementation and qualification pending.

## Objective
Accelerate repeated semantic scans for IDE, MCP and agent workloads while retaining SQLite as the sole static persistence engine. Preserve facts-v1, qualified string edge keys, existing CLI/AQL/MCP results, evidence certainty, coverage gaps and snapshot semantics. No guest runtime, GC or JIT dependency; Rust host implementation only.

## Baseline and scope
Read STORE.md, QUERIES.md and ACCEPTANCE.md before implementation. Existing units and fact tables (functions, bindings, refs, field_refs, calls, flows, guards, sites) remain authoritative. First benchmark existing SQL and covering indexes; optimize only measured bottlenecks. Pilot calls and refs, then flows, guards, sites and symbol attributes. Do not assume complete linked-package coverage. Runtime and proof attachments retain independent snapshots.

## Dual physical representation: deliberately trade disk space for query speed
This is a persistent hybrid row/column store, not a migration from rows to columns. When enabled, selected semantic facts MUST coexist in both representations inside the same SQLite database: the complete authoritative row-oriented records and a redundant, independently encoded column-oriented projection of those same facts. The columnar copy is a materialized secondary index, not a second source of truth. It must survive process restarts and be rebuildable from canonical rows.

For example, a call fact remains in the calls table for indexed point lookups and transactional updates, while caller, callee, certainty and source-location columns are also stored in packed column chunks for batch scans. The planner chooses either representation per query, or combines them within one pinned snapshot with equivalent results. Never require users to choose one exclusive storage layout.

Accept increased persistent disk usage, index build cost and write amplification in exchange for lower query latency and memory bandwidth on suitable workloads. Compression may reduce the additional footprint; no fixed duplication ratio or speedup is promised. Measure row-only versus dual-layout database size, WAL peak, compaction overhead, refresh latency and query latency, including covering-index baselines. Allow operators to enable or disable materialization per fact family and set storage budgets; disabling or evicting the derived copy must never remove canonical facts. Once enabled, stale or incomplete projections must fall back to SQL until rebuilt; they must never silently return partial answers.

## Physical design
Derived immutable per-unit segments, subdivided into bounded batches (experiment with 4K–64K rows). Store each column as a separate SQLite BLOB row so projection need not fetch unrelated columns. Suggested logical tables (names provisional):
- column_segments: segment_id, unit_id FK ON DELETE CASCADE, unit receipt, fact kind, ordinal, row_count, format_version, schema fingerprint.
- column_chunks: integer primary key, segment_id FK ON DELETE CASCADE, column_id, codec, decoded_length, checksum, data; unique(segment_id,column_id).
- column_manifest: fact generation, refresh identity, format version, complete flag.
Use explicit little-endian fixed-width arrays, validity bitmaps, local dictionaries for qualified keys, checked offsets, bit packing and delta encoding where beneficial. Preserve duplicate facts and null distinctions. Min/max metadata and optional Roaring bitmaps must never introduce false negatives. No raw Rust struct serialization. SQLite incremental BLOB reads are optional; use rowid tables for that API (https://sqlite.org/c3ref/blob_open.html).

## Publication and recovery
Start with a derived accelerator built from a consistent authoritative read snapshot. Publish complete manifest and chunks in one IMMEDIATE transaction after verifying generation and refresh identity; reject stale builds. Readers pin one SQLite read transaction and use accelerator only if manifest matches that snapshot and all required chunks are valid; otherwise execute existing SQL. Never mix generations. Preserve no-op refresh behavior and unaffected canonical rowids. Unit replacement invalidates affected segments; unchanged unit chunks may be reused only with matching receipts and schema. A missing, corrupt or unsupported accelerator is rebuildable, not evidence of absent facts. Do not alter canonical fact receipt or snapshot digest. Later evaluate atomic refresh integration and background compaction only if measurements justify it. No external source export.

## Execution
Rust batch decoder and scalar reference implementation first; bounded allocations and checked arithmetic. Projection, predicate pruning, bitmap intersections, late materialization, then optional runtime-dispatched SIMD (NEON/AVX2) and bounded parallel scans. Preserve stable ordering, multiplicity, certainty and query budgets; cancellation/deadline checks must cover Rust work as well as SQLite VM work. Graph traversal may use derived CSR adjacency arrays in a later phase, preserving qualified keys and unknown edges. No arbitrary SQL exposed over MCP. Existing SQL path remains default until qualification; explicit opt-in and rollback by dropping derived tables only.

## Implementation milestones
- P0: inventory hot queries and EXPLAIN QUERY PLAN; benchmark row and covering-index baselines.
- P0: versioned format, migration, bounded codec, manifest and snapshot admission.
- P0: per-unit build/rebuild, stale rejection, fallback, atomic publication and crash recovery.
- P0: differential calls/refs query pilot, including rejected units and uncertainty.
- P1: compression, SIMD, bitmap filtering, flows/guards/sites, parallel scans.
- P1: graph adjacency and compaction only after evidence; optional Arrow export and read-only virtual tables later.

## Qualification gates
Compare normalized SQL and accelerator results including duplicates, nulls, ordering, certainty, rejected units and generation. Property-test random replace/delete/no-op sequences against clean rebuilds. Model publication, stale build, reader pinning and crash interleavings in Rust; assert no mixed-generation results, no false-negative pruning, and rollback safety. Fuzz malformed codecs, lengths, offsets, checksums and decompression bombs; bound memory, time and input sizes. Inject failures before/after transaction commit, test concurrent readers/writers, old schema migration and fallback. Benchmark 1M/10M/100M synthetic facts plus representative trusted workspaces, cold/warm cache, p50/p95/p99 latency, disk bytes, peak RSS, refresh cost and write amplification. Compare covering indexes and report regressions; no claimed speedup without measurements. Run locked Rust tests, fmt and clippy on exact head; record PASSED/FAILED/NOT_EXECUTED explicitly. No merge or readiness claim from this proposal.
