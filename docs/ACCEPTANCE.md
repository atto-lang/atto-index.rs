# 1.0 acceptance criteria

| # | Criterion | Evidence today |
| --- | --- | --- |
| 1 | Incremental indexing yields normalized facts equal to a clean index | `tests/acceptance.rs::a1` |
| 2 | Unrelated units are not rewritten | `a2` (rowids and generation of other units unchanged) |
| 3 | Facts come from compiler analysis, not text scanning | `a3`; the producer records in the checker's own scope and overload resolution (atto-source.rs `index_export`) |
| 4 | Tier 1 compilers emit compatible facts | **open**: only atto-source.rs emits. Next: Java and LLVM producers plus a normalized-facts differential suite in atto-platform-conformance |
| 5 | Real local MCP clients can query the DB | `tests/mcp.rs::a5` (stdio JSON-RPC); manual check with Claude Code still to do |
| 6 | Interrupted updates preserve the last consistent index | `a6` (reader rejection plus transaction rollback); a kill -9 soak test is still open |
| 7 | Stale or incomplete information is identified | `a7` (stale/unindexed/missing), `coverage: partial`, `rejected_units` |
| 8 | No guest runtime overhead or dependency | `--index` only records in the checker when enabled; the guest Wasm is unchanged. A byte-identical artifact test is still open |
| 9 | Possible, proven, observed and unknown stay distinguishable | `a9`; vocabulary in QUERIES.md |
| 10 | Works offline | no network code; SQLite is bundled; fixtures are checked in |

Beyond 1.0: embeddings, runtime tracing, semantic history, and unrestricted symbolic analysis.
