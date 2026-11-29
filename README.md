# AttoIndex

Compiler-native semantic indexing for AttoLang. Local-first, incremental SQLite sidecar; no guest runtime dependency. The shared compiler fact contract and query engine are developed through reviewed pull requests.

Organization policy: [AGENTS.md](https://github.com/atto-lang/.github/blob/main/AGENTS.md).

## Initial implementation (v1)

Rust host-side library and JSON CLI. SQLite WAL, generation-checked atomic unit deltas, explicit dependencies, semantic graph and bounded path queries. The database is scoped to one compiler/configuration fingerprint. Index data is sensitive source-derived material; keep it in an access-controlled workspace.

```sh
cargo test
mkdir -p .atto/index
cargo run -- init .atto/index/semantic.db config-fingerprint
cargo run -- apply .atto/index/semantic.db delta.json
cargo run -- affected .atto/index/semantic.db 10000 changed-unit
cargo run -- mcp .atto/index/semantic.db
cargo run -- status .atto/index/semantic.db
cargo run -- paths .atto/index/semantic.db entry target CALLS 12 10000
```

See [protocol](spec/v1.md). This is a foundation, not a claim that any compiler currently emits these facts or that static paths are feasible. Compiler adapters, expanded MCP interoperability, SSA, SMT and runtime tracing remain follow-up work.

## AttoLang 1.0 release requirement

AttoIndex and its offline local MCP interface are mandatory release gates. See the proposed canonical acceptance contract in atto-spec PR #400 and roadmap PR #59. This branch is not release-qualified.

Local MCP client configuration (use a locally built executable and the absolute index path):

```json
{
  "mcpServers": {
    "atto-index": {
      "command": "/absolute/path/to/atto-index",
      "args": ["mcp", "/absolute/workspace/.atto/index/semantic.db"]
    }
  }
}
```

The server opens SQLite read-only with query_only enabled and does not listen on any network port. It exposes index_status, index_find, index_related, index_paths and index_freshness. The latter compares a complete supplied compiler manifest to committed unit fingerprints, reporting added, changed and removed units; it never independently attests filesystem freshness. Name lookups report generation and truncation.

```sh
atto-index freshness semantic.db manifest.json
```
