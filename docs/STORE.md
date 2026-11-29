# Store and incrementality

The store is a single SQLite file, `.atto/index/static.sqlite` (WAL, `foreign_keys=ON`).

- `units` has one row per source file: path, sha256, size and mtime (the stat fast path), compiler identity, outcome, the diagnostic, the source text (for snippets), and the generation that wrote it.
- Each fact table (`functions`, `bindings`, `refs`, `field_refs`, `calls`, `flows`, `guards`, `sites`) carries `unit_id REFERENCES units ON DELETE CASCADE`.
- Edges refer to **qualified string keys**, never to row ids.

## Contract

1. **Re-indexing one unit rewrites only that unit.** `replace_unit` deletes the unit's row (cascading to its facts) and inserts the new facts, all in **one transaction**. Rows of other units, including their rowids and generation, are untouched (test `a2`).
2. **Incremental equals clean.** After any sequence of replaces, the normalized facts equal those of a clean index of the final sources (test `a1`).
3. **Crash safety.** A malformed facts file is rejected before the transaction opens. A constraint failure mid-transaction rolls back. Either way the last consistent index survives (test `a6`). SQLite WAL gives the same guarantee across process crashes and power loss.
4. **Freshness.** `update` skips files whose size, mtime and compiler version are unchanged. Otherwise it hashes the file, and an equal hash only refreshes the stat record. `status ROOT` and MCP `atto_index_status` report stale, unindexed and missing units (test `a7`). With `serve --auto-refresh`, every tool call first runs an incremental update.
5. **Generations.** `meta.generation` grows by one per committed change. Every answer carries `snapshot.generation`.

`update` compiles changed units in parallel (`--jobs`) with `attoc --check FILE --index OUT --index-unit FILE`, then ingests them serially (one writer).

## Cross-unit edges

Today the producer indexes single source files, so every call resolves inside its unit. For linked packages, producers will emit callee keys qualified by the *defining* unit. Because edges are keys, a callee unit can be re-indexed without touching its callers' rows.
