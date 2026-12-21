# Regular (row) vs columnar storage

## Regular: the transactional store

`.atto/index/static.sqlite` is row-oriented SQLite. Every fact row carries
`unit_id`; replacing one unit deletes and re-inserts only that unit's rows
in one transaction, guarded by the store generation. This is the right
shape for incremental, crash-safe, transactional updates — and the only
authoritative copy. See `docs/STORE.md`.

## Columnar: derived scan projection

`src/columnar.rs` projects a snapshot of an allowlisted table into an
`ACOL` v1 file: string columns dictionary-encoded, row groups of 1024 rows
with SHA-256 checksums, projection and single-column equality filters that
do not decode unneeded columns. It is derived and rebuildable at any time;
never write facts back through it.

```sh
atto-index columnar export calls calls.acol [--db PATH]
atto-index columnar scan calls.acol callee=main --columns fn,line
```

Allowlisted tables: `calls`, `functions`, `bindings`, `flows`, `guards`,
`sites`. Anything else is refused. Bounds: 256 MiB file, 1M rows, 4096 row
groups, 64 columns, 64k dictionary entries, 1 MiB strings. Truncated,
corrupt or trailing-byte files fail closed.

## When to use which

| Need | Use |
| --- | --- |
| Incremental update, crash safety, one-unit replacement | Row store (SQLite) |
| Semantic queries, MCP, PR analysis | Row store |
| Bulk scan / projection over a snapshot (analytics, exports) | Columnar export |
| Similarity search | `vectors` table + `similar` |

Columnar files are snapshots: they go stale when the store advances. The
store generation at export time is the freshness contract; re-export to
refresh. No ClickHouse, Parquet or external engine is involved — this is a
small, auditable, dependency-free format for this crate's own tables.
