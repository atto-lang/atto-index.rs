> **AI agent instructions (organization-wide):** Before working on code, issues, or pull requests, read and follow the [organization `AGENTS.md`](https://github.com/atto-lang/.github/blob/main/AGENTS.md).

# atto-index.rs — AttoIndex

A compiler-native semantic index for AttoLang. LLM agents, IDEs and humans query it instead of rebuilding program structure with `grep`.

The compiler already resolves names, overloads, scopes, calls, branches, ownership and actor messages. With `--index` it writes those facts out (`atto-index-facts-v1`). This crate keeps them in an **incremental SQLite store** and answers questions that text search cannot:

| Question | Tool |
| --- | --- |
| How can execution reach `pay.atto:142`, and which branch conditions must hold? | `paths`, `conditions` |
| Which variables carry or derive from this value, across functions and actor messages, whatever their names? | `related` / `origin` / `descendants` |
| What influences this line, and what does it influence? | `slice` (data and control dependence) |
| Who calls this, transitively, and under what conditions? | `callers`, `callees` |
| What does this do: IO, suspension, spawn/send? | `effects` |
| Who spawns or sends to this actor, and with what values? | `actors` |
| What might break if I change this? | `impact` |
| Give me only the code relevant to this task. | `context` (token-budgeted) |

Every answer reports its own uncertainty:
- the coverage gaps of the functions involved;
- edge certainty (`EXACT` / `MAY` / `UNKNOWN`);
- path feasibility (`structural`; opposite-text hints are not proof);
- rejected units;
- a store snapshot.

## Quick start

```sh
# compiler with --index (atto-lang/atto-source.rs, branch feat/index-facts-v1-20261129)
export ATTOC=/path/to/attoc
atto-index update .                     # first run indexes everything
atto-index update .                     # later runs re-index only changed files
atto-index paths src/pay.atto:7
atto-index related 'process#payable' up
atto-index serve --mcp --root . --auto-refresh   # for LLM clients
```

MCP client configuration (the public command is `atto index`; `atto-index` is the extension binary the `atto` CLI dispatches to):

```json
{ "mcpServers": { "atto-index": { "command": "atto", "args": ["index", "serve", "--mcp", "--root", "/project", "--auto-refresh"] } } }
```

## Layout

```
.atto/
├── index/
│   ├── static.sqlite     # this crate (compiler facts)
│   ├── runtime.sqlite    # atto-coverage.rs (observed evidence), ATTACHed as runtime.*
│   └── proofs.sqlite     # verification results (planned), ATTACHed as proofs.*
└── coverage/{maps,runs,reports}
```

The three databases are physically separate. Rebuilding the static index never destroys runtime evidence, and importing runtime evidence never requires re-indexing. `serve --mcp --attach runtime=.atto/index/runtime.sqlite` joins them under one query interface.

## Documents

- [docs/FACTS_V1.md](docs/FACTS_V1.md): compiler → index wire format (normative). JSON Schema: [schema/atto-index-facts-v1.schema.json](schema/atto-index-facts-v1.schema.json)
- [docs/STORE.md](docs/STORE.md): SQLite schema and the incrementality contract
- [docs/QUERIES.md](docs/QUERIES.md): tools, certainty vocabulary, MCP
- [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md): 1.0 release acceptance criteria and their tests
- [docs/PR.md](docs/PR.md): PR-scoped semantic diff, conflict and impact report (`atto index pr`)
- [docs/ROADMAP.md](docs/ROADMAP.md): milestones

## Status

This is the first vertical slice. One compiler emits facts (atto-source.rs, single source files). See [docs/ROADMAP.md](docs/ROADMAP.md) for what is not yet indexed. Gaps are reported per function rather than hidden.

### MCP trust boundary

MCP exposes typed queries only; arbitrary SQL remains a local developer CLI operation. Attachments are operator-selected existing files opened with `mode=ro`, with validated aliases. MCP input and output have explicit size limits. No guest runtime or JIT dependency.

### Runtime coverage integration

Use the operator-selected runtime database:
`atto index serve --mcp --db static.sqlite --attach runtime=runtime.sqlite`
(internal binary until main CLI index dispatch is integrated).
Typed tools: `atto_index_coverage_manifest`, `atto_index_coverage_maps`,
`atto_index_coverage_gaps`. Gaps include covered critical sites without
eligible assertion receipts. The latter is diagnostic, not policy qualification.

Facts-v1 manifest profile: compact JSON object {"config":"atto-index-facts-v1",
"units":[[path,fingerprint],...]} sorted by binary path; fingerprint is SHA-256
of compact JSON array [source_sha256,compiler,compiler_version,compiler_git_sha
(or null),schema,outcome]. Reject empty/rejected units. The compiler must emit
the identical digest in its coverage map. This profile differs from the older
graph-store profile; neither is silently substituted. The digest binds declared
unit metadata only, not independently authenticated compiler flags or source bytes.
Unmapped or ambiguous semantic keys remain explicit; no line-based guessing.

## Release-blocking consolidation

AttoIndex is mandatory for AttoLang 1.0, alongside [AttoCoverage G8](https://github.com/atto-lang/atto-coverage.rs). #5/#6 are the canonical JSONL/store candidate; #1/#2 remain open until their unique reverse dependency, idempotence, graph slice and parity invariants are ported and tested. No second database engine is required. A canonical record multiset digest detects divergent facts for the same currently stored source/compiler identity; an exact retransmission with the same source snippet is write-free. Compiler identity changes invalidate prior refresh results. Linked packages, function-level updates, SSA value versions, proof certificates and independently executed Tier 1 producers remain release blockers. No guest runtime dependency; no release certification.

The fuller Java producer is #2139. The parent branch's five position-free differential fixtures and parity command are retained. The earlier partial projection has been retired. The dependency dimension planner and conservative location/proof checks remain host-only; no release certification.

## Local web console (preview)

`atto index serve --port 7402` launches the parent's embedded loopback-only console. Its explicit token gate, typed read-only AQL services, and separate opt-in PR analyzer are preserved in this integration. The console is a preview pending executed socket and Rust tests. See the parent README and implementation for the exact operating contract.

Typed AQL operations install a temporary SQLite progress hook (2,000 callbacks at 1,000 VM instructions, or a two-second elapsed-time check) and clear it on success/error/unwind. Read-only database busy timeout is 250 ms. These are cooperative SQLite limits, not a hard process-wide deadline or memory ceiling; direct non-AQL MCP tools, graph materialization and OS scheduling remain outside this guarantee.
