# Store and incrementality

The store is a single SQLite file, `.atto/index/static.sqlite` (WAL, `foreign_keys=ON`).

- `units` has one row per source file: path, sha256, size and mtime (the stat fast path), compiler identity, outcome, the diagnostic, the source text (for snippets), and the generation that wrote it.
- Each fact table (`functions`, `bindings`, `refs`, `field_refs`, `calls`, `flows`, `guards`, `sites`) carries `unit_id REFERENCES units ON DELETE CASCADE`.
- Edges refer to **qualified string keys**, never to row ids.

## Contract

1. **Re-indexing one unit rewrites only that unit.** `replace_unit` deletes the unit's row (cascading to its facts) and inserts the new facts, all in **one transaction**. Rows of other units, including their rowids and generation, are untouched (test `a2`).
2. **Incremental equals clean.** After any sequence of replaces, the normalized facts equal those of a clean index of the final sources (test `a1`).
3. **Crash safety.** A malformed facts file is rejected before the transaction opens. A constraint failure mid-transaction rolls back. Either way the last consistent index survives (test `a6`). WAL with synchronous=FULL is used for durability; actual device/power-loss behavior remains a qualification obligation.
4. **Freshness.** `update` hashes every source file, even if size and mtime match. An equal source hash under the same resolved compiler binary digest, declared Git SHA, version, workspace root and refresh profile reuses existing facts without any metadata write. A changed identity requires all previously live units to be replaced or deleted atomically. Manual ingestion invalidates the refresh identity. `status ROOT` and MCP `atto_index_status` report stale, unindexed and missing units. Compiler outputs must match unit path, source hash and compiler version. The source is rechecked before ingest; filesystem edits after recheck remain possible. Workspace-wide publication is generation-checked and atomic. Compiler executable bytes are hashed before and after refresh. This is not attestation of dynamically loaded libraries, environment, or an adversarial filesystem. Linked dependencies remain unsupported until a complete compiler dependency manifest is available.
5. **Generations.** `meta.generation` grows by one per committed change. Every answer carries `snapshot.generation`.

`update` compiles changed units in parallel (`--jobs`) with `attoc --check FILE --index OUT --index-unit FILE`, then commits all replacements and deletions in a single SQLite transaction guarded by the starting generation. A no-op refresh writes no rows and does not advance the generation. A compiler rejection with a matching rejected fact stream is valid partial evidence; an operational failure rolls back the entire refresh. One exception: when the compiler exits 2 with `E_INDEX_DEPENDENCY_UNVERIFIED` and writes no facts, it is declining that one file, not failing. The file is stored from its source alone, as rejected with that code, and listed under `source_only` in the reply.

## Cross-unit edges

Today the producer indexes single source files, so every call resolves inside its unit. For linked packages, producers will emit callee keys qualified by the *defining* unit. Because edges are keys, a callee unit can be re-indexed without touching its callers' rows.

A receipt table stores the SHA-256 of canonical sorted serialized fact records (multiplicity retained), outcome, diagnostic and line count. Same source/compiler/schema identity with divergent receipt rejects the transaction. Identical receipts with identical stored source are no-ops. Legacy rows without receipts must be replaced once. Changing the workspace/compiler executable identity deliberately bypasses receipt reuse for the whole configuration. This is current-state integrity, not authentication or historical proof.

### Canonical workspace identity
Scanned unit paths use lossless UTF-8 normal components joined by `/`. Reject reserved colon/backslash, control characters, empty/dot/dot-dot components and duplicate normalized identities rather than conflating two source files. JSONL admission uses the same path validator and requires lowercase SHA-256 source identity. This is not a filesystem sandbox: symlink replacement and concurrent workspace mutation still require trusted workspace isolation or immutable snapshots. Case-folding/Unicode normalization across different filesystems remains outside this profile.

### Producer admission and bounded files
The closed-unit refresh lane accepts only exit 0 with accepted facts or exit 1 with rejected facts; other exits and signals abort publication even when a sidecar exists. The identity probe must describe the exact known source and logical path, an accepted outcome with no diagnostic and a nonempty compiler identity/version and main declaration. Source and sidecar reads are capped at 16 MiB and 64 MiB per file, respectively. Identity probe, refresh and PR compiler invocations use a 60-second direct-child watchdog, closed stdin, discarded stdout and at most 64 KiB of diagnostics. Refresh uses at most 16 workers and the process admits at most 16 outstanding diagnostic readers. An outstanding reader retains its permit until it exits; admission fails closed at capacity. This is not process-tree isolation, a hard wall-clock guarantee, a workspace-wide deadline or a memory sandbox. Git subprocesses remain outside the watchdog.

### Persistent dependency manifest v1 (closed-unit, host API)
`dependency_store::publish` stores a complete compiler-declared function manifest for an already committed fact generation and SHA-256 of `refresh_identity_v1`. It checks exact function inventory, declared-full accepted facts, consumed dimension hashes, reanalysis receipts for changed/new functions and every function in changed units, and current generation/configuration inside an IMMEDIATE transaction. Unchanged declaration/dependency rows are untouched. Cycles use deferred foreign keys; stale/dangling consumption rejects. `current` refuses a stale generation/configuration. This is a separate publication, not atomic combined fact+manifest refresh: after fact changes, readers must see stale until republished. Receipt claims and fingerprint contents are not independently authenticated. Closed-unit profile only; linked imports, synthetic lookup dependencies, actual compiler fingerprint emission, and function-level fact replacement remain pending. No release qualification.

The declared manifest additionally must include an interface dependency for every indexed exact direct call to a known callable. Publication and current-manifest reads independently derive this lower bound from the stored call facts; an omitted edge rejects. This does not establish completeness of unknown calls, lookup dependencies, implementation or analysis dimensions. The finite SQLite oracle in formal/dependency_edges.py exercises duplicate calls, unknown targets and certainty/kind distinctions.


Manifest publication additionally requires the canonical SHA-256 of the ordered (unit path, source SHA-256, stored fact-receipt SHA-256) inventory, obtained with `capture_fact_digest`. Missing receipts fail closed. The digest is checked inside the writer transaction and on reads; matching generation numbers alone cannot identify snapshots across databases. This is a trusted SQLite receipt binding, not tamper-proof database or compiler attestation.

### Upgrade from the unbound dependency manifest
Opening a writable index with the old three-column snapshot layout atomically removes only the legacy dependency manifest and creates the exact-fact-bound layout. Static fact rows and generation are preserved; a new manifest requires explicit reanalysis receipts. No legacy digest is fabricated. Unexpected layouts fail closed. Read-only legacy handles cannot return an exact-bound current manifest until a writable upgrade. This is a derived-layer migration, not a full database trust or compiler provenance proof. The executable migration model verifies all 512 small dependency graphs, injected rollback, repeated upgrade, fresh and unsupported schema controls.

### Atomic combined publication (host API)
`dependency_store::apply_combined` stages unit replacements/deletions and the complete manifest inside one IMMEDIATE transaction. Requires expected base generation, base inventory digest, compiler refresh identity and independently prepared final fact digest. Any error rolls back both layers. A no-op does not advance generation or rewrite rows. Compiler-produced fingerprints, normal CLI update integration and authenticated reanalysis receipts remain pending.

Combined publication also checks the expected *base* configuration SHA-256 (or explicit absence) in the transaction. The intended new identity alone cannot identify a prior snapshot. The monotone fixed-point reference model assumes finite dimension changes and explicit transfer edges; it is not a proof that arbitrary compiler summaries converge.

### Function-granular fact row retention (closed-unit)
When a full fresh compiler export is accepted under the same refresh identity and producer metadata, each function's exact canonical record multiset (including source positions, all kinds and multiplicity) is hashed. Existing unit IDs and unchanged function/owned rows are retained; changed/deleted owners are removed before reinsertion using the shared record insertion path. Legacy units without a complete receipt inventory, partial/rejected units and changed compiler identities use full replacement. This is storage incrementality, not skipped compiler analysis or position-independent semantic identity. Dependencies still require the existing manifest validation and reanalysis receipts. No linked-package admission or new guest dependency.

### Operational signals (derived from source tokens)
`schema/operational_signals_v1.sql` adds `op_scans_v1`, `op_functions_v1`, `op_sites_v1` and `op_calls_v1`. They are read from `units.source`, replaced in the same transaction as the unit's facts, and removed with the unit. They are lexical evidence and are never joined into a fact table. `update` fills them in for units indexed earlier without advancing the generation. As with every additive table, a database from an older version must be opened once by a writer (`atto-index update`) before read-only commands accept it. See [OPERATIONAL_QUESTIONS_V1.md](OPERATIONAL_QUESTIONS_V1.md).

`schema/runs_v1.sql` is not part of this database. It defines `runs.sqlite`, which sits beside it and is written only by `atto-index run`; see [LOCAL_RUNS_V1.md](LOCAL_RUNS_V1.md).

`schema/races_v1.sql` defines `races.sqlite`, also beside it, written only by `atto-index races ingest`; see [RACES_V1.md](RACES_V1.md).

`schema/agents_v1.sql` defines `agents.sqlite`, also beside it, written only by `atto-index serve --mcp` and by Disconnect in the console; see [CONSOLE.md](CONSOLE.md).
