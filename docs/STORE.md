# Store and incrementality

The store is a single SQLite file, `.atto/index/static.sqlite` (WAL, `foreign_keys=ON`).

- `units` has one row per source file: path, sha256, size and mtime (the stat fast path), compiler identity, outcome, the diagnostic, the source text (for snippets), and the generation that wrote it.
- Each fact table (`functions`, `bindings`, `refs`, `field_refs`, `calls`, `flows`, `guards`, `sites`) carries `unit_id REFERENCES units ON DELETE CASCADE`.
- Edges refer to **qualified string keys**, never to row ids.

## Contract

1. **Re-indexing one unit rewrites only that unit.** `replace_unit` deletes the unit's row (cascading to its facts) and inserts the new facts, all in **one transaction**. Rows of other units, including their rowids and generation, are untouched (test `a2`).
2. **Incremental equals clean.** After any sequence of replaces, the normalized facts equal those of a clean index of the final sources (test `a1`).
3. **Crash safety.** A malformed facts file is rejected before the transaction opens. A constraint failure mid-transaction rolls back. Either way the last consistent index survives (test `a6`). SQLite WAL gives the same guarantee across process crashes and power loss.
4. **Freshness.** `update` hashes every source file, even if size and mtime match. An equal hash and compiler version reuses existing facts without any metadata write. `status ROOT` and MCP `atto_index_status` report stale, unindexed and missing units. Compiler outputs must match unit path, source hash and compiler version. The source is rechecked before ingest; filesystem edits after recheck remain possible. Workspace-wide publication is generation-checked and atomic. Compiler binary/config identity remains a follow-up.
5. **Generations.** `meta.generation` grows by one per committed change. Every answer carries `snapshot.generation`.

`update` compiles changed units in parallel (`--jobs`) with `attoc --check FILE --index OUT --index-unit FILE`, then commits all replacements and deletions in a single SQLite transaction guarded by the starting generation. A no-op refresh writes no rows and does not advance the generation. A compiler rejection with a matching rejected fact stream is valid partial evidence; an operational failure rolls back the entire refresh.

## Cross-unit edges

Today the producer indexes single source files, so every call resolves inside its unit. For linked packages, producers will emit callee keys qualified by the *defining* unit. Because edges are keys, a callee unit can be re-indexed without touching its callers' rows.

## Query consistency

Each typed CLI/MCP tool call holds one SQLite read transaction, established before traversal. A concurrent writer may commit a new generation, but a single answer's graph and generation remain from its original snapshot. Filesystem freshness is a separate observation and is not locked by SQLite. An attached runtime database is not assumed to share the same generation as the static index; artifact identity must be checked separately.
