> **AI agent instructions (organization-wide):** Before working on code, issues, or pull requests, read and follow the [organization `AGENTS.md`](https://github.com/atto-lang/.github/blob/main/AGENTS.md).

# atto-index.rs — AttoIndex

A compiler-native semantic index for AttoLang. LLM agents, IDEs and humans query it instead of rebuilding program structure with `grep`.

A compatible compiler emits the semantic facts it actually supports through `--index` (`atto-index-facts-v1`). Facts can include resolved bindings, calls, guards, value flows, actor messages and effects; unsupported analyses remain explicit gaps. This crate keeps them in an **incremental SQLite store** and answers questions that text search cannot:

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

Semantic query results expose applicable evidence and uncertainty (not every response contains every field):
- the coverage gaps of the functions involved;
- edge certainty (`EXACT` / `MAY` / `UNKNOWN`);
- path feasibility (`structural`; opposite-text hints are not proof);
- rejected units;
- a store snapshot.

## Verified status (2026-11-29, main `cc8f790`)

| Check | Result |
| --- | --- |
| `cargo test --release --locked` | **66 passed, 0 failed** (macOS arm64, stable Rust, offline). The PR end-to-end case in `tests/pr.rs` needs `ATTOC` and prints `SKIP` without it. |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `web/` crate | `cargo test` 2/2, clippy clean; `web/formal/host_model.mjs` 10,240 cases, all mutants killed |
| README commands | The smoke test, `pr --base/--head`, `parity` and `aql` below were executed as written. |
| Hosted CI | atto-lang Actions are billing-blocked (zero-step jobs are NOT_EXECUTED). Earlier heads ran on a parentless tree mirror (memebank/atto-ci, no secrets): e.g. run 46286255517, fmt + clippy + tests in debug and release, 36/36. |

**Compiler producers are not merged yet.** `attoc --index` is atto-lang/atto-source.rs#892, and `attoc --coverage=full` is atto-source.rs#897 (stacked on #892). The Java `--index-facts-v1` producer is atto-lang/atto-source.java#2139 (stacked on #2136). The checked-in fixtures under `tests/fixtures` and `tests/parity` are real output of those branches: rs and Java agree on all 264 position-free facts of the parity corpus. Until those PRs land, `update` needs an `attoc` built from #892.

**Reference tooling language.** `tools/*.py` and parts of `formal/` are Python and Node reference models. Under the organization's Rust-first tooling rule they are migration debt to port to Rust, not precedent.

## Current implementation and quick start

The Rust host implementation is present on `main` (crate version 0.1.0, Rust 1.82 or newer, bundled SQLite). This is development software, not a qualified AttoLang 1.0 release. Build from this checkout:

```sh
cargo build --locked --release
cargo test --locked
export PATH="$PWD/target/release:$PATH"
```

For a smoke-test using the checked-in facts (no compiler installation required), run from this repository's root:

```sh
mkdir -p .atto/index
atto-index ingest tests/fixtures/pay.jsonl --source tests/fixtures/src/pay.atto
atto-index paths src/pay.atto:7
atto-index status
atto-index parity tests/parity/pay.rs.jsonl tests/parity/pay.java.jsonl
```

The fixture comparison is not a fresh compiler execution. Use a separate database for fixture experiments and real projects.

From an Atto workspace, select an independently built compiler that supports the facts-v1 protocol. The updater probes `attoc --check FILE --index FACTS` and uses `--index-unit` for project-relative unit identities during refresh; not every Atto backend supports this contract.

```sh
export ATTOC=/path/to/attoc
atto-index update . --jobs 4
atto-index update .                         # unchanged content is reused
atto-index status .
atto-index resolve main
atto-index paths src/pay.atto:7
atto-index related 'process#payable' up
atto-index serve --mcp --root . --auto-refresh
```

The default database is `.atto/index/static.sqlite` under the workspace root; override with `--db PATH`. The updater hashes source content (mtime/size alone are insufficient), recompiles changed units in parallel and publishes updates transactionally; removed units are deleted. It is presently a unit/file-level index, not a complete linked-package incremental compiler. `--force` refreshes all units; `--attoc PATH` overrides ATTOC. Alternatively import compiler facts with `atto-index ingest FACTS.jsonl --db PATH` (optional `--source FILE`).

### Query interfaces

| Interface | Example |
| --- | --- |
| Symbol/graph | `atto-index describe main`, `atto-index callers main 3`, `atto-index refs main` |
| Lineage/slices | `atto-index slice src/pay.atto:7 backward`, `atto-index origin TARGET` |
| Effects, actors, impact | `atto-index effects main`, `atto-index actors`, `atto-index impact main` |
| Agent context | `atto-index context main bug 6000` |
| Producer comparison | `atto-index parity LEFT.jsonl RIGHT.jsonl` (nonzero on differences) |
| Local SQL | `atto-index query "SELECT * FROM units"` (bounded read-only developer query) |
| Typed AQL v0 | `atto-index aql "$(printf 'call atto_index_resolve\ntarget = \"main\"')"` |
| AQL preview | `atto-index aql-preview 'FROM index.manifest'` |

Use a direct binary in MCP client configuration; the public spelling `atto index` requires a compatible main CLI dispatcher and is not supplied by this crate.

```json
{"mcpServers":{"atto-index":{"command":"atto-index","args":["serve","--mcp","--root","/absolute/project","--auto-refresh"]}}}
```

Without auto-refresh, query an existing database and check freshness with `status`. Auto-refresh invokes the configured compiler and writes the index; it is not a read-only filesystem operation. The tool queries themselves do not edit source.

## Layout

```
.atto/
├── index/
│   ├── static.sqlite     # this crate (compiler facts)
│   ├── runtime.sqlite    # atto-coverage.rs (observed evidence), ATTACHed as runtime.*
│   └── proofs.sqlite     # verification results (planned), ATTACHed as proofs.*
└── coverage/{maps,runs,reports}
```

Static and runtime databases are physically separate; the proofs database and coverage artifact directories shown above are intended layout, not automatically created here. No integrated proof-certificate query or qualification workflow is implied. Rebuilding static facts need not destroy runtime evidence. `atto-index serve --mcp --attach runtime=.atto/index/runtime.sqlite` exposes typed cross-store diagnostics; independent files do not share an atomic snapshot.

## Documents

- [docs/FACTS_V1.md](docs/FACTS_V1.md): compiler → index wire format (normative). JSON Schema: [schema/atto-index-facts-v1.schema.json](schema/atto-index-facts-v1.schema.json)
- [docs/STORE.md](docs/STORE.md): SQLite schema and the incrementality contract
- [docs/QUERIES.md](docs/QUERIES.md): tools, certainty vocabulary, MCP
- [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md): 1.0 release acceptance criteria and their tests
- [docs/PR.md](docs/PR.md): PR-scoped semantic diff, conflict and impact report (`atto index pr`)
- [docs/ROADMAP.md](docs/ROADMAP.md): milestones
- [docs/AQL_V0.md](docs/AQL_V0.md): experimental typed-call grammar (distinct from the workbench preview)
- [docs/PR_SNAPSHOT_V1.md](docs/PR_SNAPSHOT_V1.md): local Git snapshot reference and identity limits
- [docs/PR_BINDING_V1.md](docs/PR_BINDING_V1.md): binding static and runtime evidence to an exact Git candidate
- [docs/DECLARATION_PARITY.md](docs/DECLARATION_PARITY.md): scoped declaration parity (LLVM pilot)

## Implementation status

The current source includes the incremental facts store, query engine, stdio MCP, dependency-dimension planner, bounded reference proof checks, facts parity comparison, PR evidence snapshots and local web/AQL preview. Compiler-native Rust producer fixtures exist; Java producer work and differential fixtures are tracked separately. This README does not certify any producer's current exact-head execution or Tier 1 parity. The dependency-dimension planner and restricted proof checker are host reference components, not live linked-package invalidation or a general SSA proof system. Source-bound parity ([#16](https://github.com/atto-lang/atto-index.rs/pull/16), `parity-source`) and the scoped LLVM declaration pilot ([#15](https://github.com/atto-lang/atto-index.rs/pull/15), `parity-declarations`) are on main. See the acceptance criteria and roadmap for open work; older branch-specific statements in linked documents may lag main.

### MCP trust boundary

MCP exposes typed queries only; arbitrary SQL remains a local developer CLI operation. Attachments are operator-selected existing files opened with `mode=ro`, with validated aliases. MCP input and output have explicit size limits. No guest runtime or JIT dependency. Explicitly opting into `--root DIR --allow-pr` exposes a separate PR analyzer capable of invoking Git and the configured compiler; only use it in trusted workspaces.

### Runtime coverage integration

Use the operator-selected runtime database:
`atto-index serve --mcp --db static.sqlite --attach runtime=runtime.sqlite`.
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

## PR-scoped evidence

The current CLI accepts the following strictly positional, local, read-only commands over prebuilt databases:

```sh
atto-index pr snapshot STATIC_DB
atto-index pr delta ANCESTOR_DB BASE_DB HEAD_DB ANCESTOR_ID BASE_ID HEAD_ID
atto-index pr candidate ANCESTOR_DB BASE_DB HEAD_DB MERGE_DB ANCESTOR_ID BASE_ID HEAD_ID MERGE_ID
```

Use the returned `snapshot_id` for each expected identity. Reports describe declared static facts and merge-candidate differences, not an authorization to merge, proof of feasibility or fresh GitHub attestation. The Git-aware analyzer is also available from the binary and the opt-in MCP tool `atto_index_pr` (`serve --mcp --root DIR --allow-pr`). It compiles the merge base, base and head straight from git objects (cached by blob), and reports semantic diffs, caller impact, `git merge-tree` conflicts and the semantic conflicts git cannot see ([docs/PR.md](docs/PR.md)):

```sh
ATTOC=/path/to/attoc atto-index pr --base main --head feature [--repo DIR] [--runtime runtime.sqlite]
atto-index pr --pr 42 [--remote origin]     # uses the local gh and git logins only
```

## Local web console (preview)

```sh
export ATTO_WEB_TOKEN="$(openssl rand -hex 32)"
atto-index serve --db .atto/index/static.sqlite --port 7402
```

Open http://127.0.0.1:7402/ and supply the token to the local console. Add `--attach runtime=.atto/index/runtime.sqlite` to query coverage. The server binds IPv4 loopback only, validates Host/Origin and bearer token for query requests, and accepts bounded typed read-only AQL preview queries. It is not an HTTP MCP endpoint; keep the token private and do not expose the server remotely. Socket/authentication tests exist in source; their presence is not evidence of current-head execution. The cooperative SQLite execution budget ([#13](https://github.com/atto-lang/atto-index.rs/pull/13)) is on main; see the last section.

## Release-blocking acceptance

AttoIndex is mandatory for AttoLang 1.0 alongside [AttoCoverage G8](https://github.com/atto-lang/atto-coverage.rs), but neither is release-certified. The ten acceptance criteria in [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md) cover incremental correctness and efficiency, compiler-native intelligence, Tier 1 parity, MCP interoperability, crash safety, freshness, runtime independence, evidence integrity and offline operation.

Remaining priorities:

- Integrate complete linked-package dependency manifests, reverse invalidation and fixed-point reanalysis; demonstrate incremental equals clean and retain unaffected function rows.
- Emit independently validated interface/implementation/analysis fingerprints and versioned SSA def-use identities, including ownership, actor and error edges.
- Extend real compiler-native producers across Tier 1 backends, run differential fixtures on exact commits, and verify index-on/off guest artifact independence.
- Check proof certificates independently. Structural paths, reference dominance checks and restricted contradiction models are not general feasibility proofs; unknown must remain explicit.
- Execute exact-head tests, crash-recovery tests and real MCP interoperability tests. A queued or zero-step/no-runner job is NOT_EXECUTED. Check the [current workflows](.github/workflows/) and [actual runs](https://github.com/atto-lang/atto-index.rs/actions) before claiming a pass.

The host index is designed to add no guest GC, runtime linkage or JIT dependency and preserve full AOT compilation. This is a release acceptance requirement, not a claim of verified parity on every target. Keep static, observed, possible, proven and unknown evidence distinct.

Typed AQL operations install a temporary SQLite progress hook (2,000 callbacks at 1,000 VM instructions, or a two-second elapsed-time check) and clear it on success/error/unwind. Read-only database busy timeout is 250 ms. These are cooperative SQLite limits, not a hard process-wide deadline or memory ceiling; direct non-AQL MCP tools, graph materialization and OS scheduling remain outside this guarantee.
