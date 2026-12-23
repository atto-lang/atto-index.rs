# Roadmap

Done in the first slice:
- the facts v1 producer in atto-source.rs: bindings, refs, exact calls, spawn/send, lineage, guards, sites, state fields, index-on-error;
- the incremental SQLite store;
- 15 query tools;
- the read-only MCP server;
- `update` with the stat and hash fast path and parallel compiles;
- acceptance tests.

| Milestone | Scope |
| --- | --- |
| M1 Spans | End positions in the AST; expression-level `ref`/`call` spans; parameter positions |
| M2 Coverage of the language | `match` arms as guards, ternaries, closures and captures, tasks/await, try/catch/defer/recover error edges, method receivers as flows, field projections (`PROJECTED_FROM`), `request.body`-style paths |
| M3 Ownership | Import borrow_export events (move/borrow/drop/loan expiry) as `ownership_events`; queries `ownership`, `lifetime`, `deallocation-paths`; zero-GC drop plans from atto-borrow-checker.rs |
| M4 Packages | Linked-package indexing with cross-unit keys; dependency-aware invalidation (re-index dependents when an export changes) |
| M5 Runtime join | `runtime.sqlite` from atto-coverage.rs: observed sites and edges; `find_uncovered_paths`, `find_tests_covering`, `explain_coverage_gap` |
| M6 Parity | Java and LLVM producers; normalized-facts differential suite; `compare` tool |
| M7 Symbolic | Interval/SMT feasibility for `paths` (`feasible`/`infeasible` with assumptions), `proofs.sqlite` |
| M8 Extras | Semantic fingerprints (`similar`, `duplicates`), semantic diff between snapshots, SCIP export, FTS5 identifier search |

## Consolidation and verification work
The #5/#6 JSONL engine is the proposed canonical engine; preserve the #1/#2 invariants without merging competing SQLite schemas. The host-only dependency contract now separates interface, implementation and analysis fingerprint domains, validates consumed dependency fingerprints, and computes conservative reverse closure over old and new graphs (including cycles/deletions). The reference proof checker verifies ordinary non-phi def-use dominance and a restricted opposite-Boolean-SSA-literal certificate. Neither reference module is connected to real linked-package/SSA producers, and neither certifies completeness or runtime feasibility. Next: emit exact typed manifests, persist and transactionally validate dependencies, reanalyze the reverse closure, then compare function-level records and retain unchanged rows. Port the Java partial declaration/call projection to full checked producer facts with real spans; LLVM and other backends remain pending.

### Dimension-aware incremental rounds
The reference planner can now schedule direct consumers of changed interface, implementation or analysis fingerprints, without invalidating consumers of unchanged dimensions. Each newly reanalyzed consumer can produce another changed summary, so linked-package integration must iterate to a validated fixed point (or fall back to conservative whole reverse closure). New/deleted declarations and negative lookup/overload dependencies must be explicitly reported. The final transition checker rejects a stale consumed fingerprint and any changed surviving entry without a reanalysis receipt. Unchanged fingerprints are only trustworthy under a complete compiler-issued dependency contract; this is not yet integrated into the live store or compiler. No guest runtime dependency.
