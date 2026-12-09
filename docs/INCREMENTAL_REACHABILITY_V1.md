# Bounded incremental reachability v1

Status: host-only reference implementation, not a production differential-dataflow engine, linked-package impact query or correctness certificate.

## Purpose

AttoIndex impact queries need to answer which declarations can reach a changed declaration after a batch of edge insertions and deletions. Recomputing the whole relation for every edit is correct but scales poorly. This slice defines an exact, bounded reference for maintaining the non-reflexive reachability relation and returning the symmetric difference caused by one edge-delta batch.

The implementation is `src/incremental_reachability.rs`. It is not yet wired to SQLite, dependency manifests, CLI or MCP.

## Model

- A directed graph has at most 256 nodes, 4,096 edges and 65,536 reachable pairs.
- `EdgeChange::Add(edge)` and `EdgeChange::Remove(edge)` form one atomic batch.
- Duplicate edges in a batch are rejected; adding an existing edge or removing an absent edge is a no-op.
- A pair `(from, to)` is reachable only through a nonempty path. A node reaches itself only when it participates in a nonempty cycle.
- The returned `ClosureDelta` is the exact set of pairs added and removed by the batch.

## Maintenance strategy

- **Add-only batches:** each fresh edge propagates the Cartesian product of its current predecessors and successors into the closure. No full graph rescan is performed.
- **Batches containing a removal:** the bounded closure is rebuilt from the resulting edge set. Delta output is still exact, but this is not an incremental deletion algorithm and must not be reported as one.

Deletion maintenance, incremental deletion certificates, generation-qualified node identity and persisted arrangements remain open. A production implementation should replace the rebuild path before claiming scalable dynamic reachability.

## Invariants checked

- All endpoints are inside the declared node bound.
- Edge, node and pair budgets fail closed before publication.
- Batch validation completes before mutation; a rejected batch leaves the graph unchanged.
- The closure contains no pair that is not justified by a path in the current edge set.
- Every justified pair is present after each batch.
- The delta equals the exact symmetric difference between the previous and next closures.

## Evidence

Local `cargo test --release --locked` executed 97 tests (0 failed, including the six reachability tests) on macOS arm64 with rustc 1.98.0; `cargo clippy --all-targets -- -D warnings` was clean. The six reachability tests cover:

- chain, cycle, self-reachability and no-op transitions;
- bridge removal with exact lost-pair accounting;
- duplicate, contradictory, out-of-range and atomicity negatives;
- 400 deterministic randomized add/remove batches, each compared against independent full recomputation and exact added/removed deltas;
- node, edge and pair budget failures.

These are unit/reference results over a bounded host model. No SQLite, CLI/MCP, compiler producer, production graph, benchmark, formal refinement or cross-backend guest execution is claimed. Exact-head GitHub Actions remains subject to runner admission and must report actual executed steps before this slice counts as CI-qualified.

## Intended integration

1. Bind reachability nodes to snapshot-local declaration identity rather than dense temporary indices.
2. Persist per-generation closure arrangements and delta receipts in SQLite.
3. Add deletion-propagating maintenance with bounded repair, independently checked against full recomputation.
4. Expose snapshot-pinned `impact_delta` queries through CLI and MCP.
5. Compare the reference against compiler-produced dependency graphs only after source-bound identity and exact-generation pins exist.
