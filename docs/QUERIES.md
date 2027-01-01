# Queries, CLI and MCP

The CLI forms are `atto-index <tool> ...` or `atto index <tool> ...`. The MCP tool names are `atto_index_<tool>`.

| tool | input | answer |
| --- | --- | --- |
| `resolve` | name, `fn#binding`, `Owner.field`, `file.atto:LINE[:COL]`, key | entities; for a location: the enclosing function, its conditions, and the bindings on that line |
| `describe` | target | function: signature, params, locals, callers, callees, branches, gaps, source. Binding: type, references, direct flows |
| `references` | binding / field / function | resolved reads and writes, or call sites, each with conditions |
| `callers` / `callees` | target, depth | transitive edges with call-site conditions and certainty |
| `paths` | `to`, `from?`, `avoid[]`, `max_paths`, `max_depth` | shortest-first reverse paths from entry points: `sequence`, `steps`, flattened `conditions` (with `holds`), `feasibility` |
| `conditions` | `file:LINE` | intraprocedural guard chain |
| `related` | target, `up`\|`down`\|`both` | lineage nodes, each with `relation` (`DIRECT_FLOW`\|`RETURN_FLOW`\|`DERIVED`) and its edge path |
| `slice` | `file:LINE`, `backward`\|`forward` | values, control conditions and statements |
| `effects` | function | direct and transitive effects with the causing chain; async message hops are marked `~>` |
| `questions` | optional `sre` or `llm` | the ranked question catalog and what each answer can cover; see [OPERATIONAL_QUESTIONS_V1.md](OPERATIONAL_QUESTIONS_V1.md) |
| `answer` | question id, optional file, directory or function | file and line evidence with basis, limits and coverage |
| `which-log` | a runtime message | the source statements that could have produced it, best match first |
| `runs`, `run-diff`, `run-function` | run IDs, `latest`, `last-good` or `last-failed`; a function name | recorded local runs; see [LOCAL_RUNS_V1.md](LOCAL_RUNS_V1.md) |
| `races` | optional actor, `Actor.field`, file, `file:LINE` or class | races that `atto test` found; see [RACES_V1.md](RACES_V1.md) |
| `actors` | name? | handlers, spawners, senders and their payload bindings, outgoing messages, state fields |
| `impact` | target | affected functions, callers, downstream values |
| `context` | target, task (`bug`\|`refactor`\|`memory`\|`perf`\|`general`), max_tokens | a task-shaped bundle of the above, trimmed to budget |
| `status` | root? | counts, rejected units, freshness |
| `query` | SQL | read-only `SELECT`/`WITH` (recursive CTEs for custom rules); attached DBs are visible as `runtime.*` |

## Evidence vocabulary

| label | meaning |
| --- | --- |
| `EXACT` | resolved by the compiler (binding resolution, overload-resolved call target) |
| `MAY` | conservative possibility (for example a send to an actor of unknown type) |
| `UNKNOWN` | not established (unrecorded callee, partial coverage) |
| `structural` | a path exists in the call graph and branch structure; values are not checked |
| `opposite_text_hints` | identical text with opposite polarity; not a contradiction proof without value versions and invocation identity |
| `OBSERVED` | reserved for runtime evidence from `runtime.sqlite` (atto-coverage) |
| `PROVEN` | reserved for `proofs.sqlite`; never produced by static queries |

A conservative possibility is never reported as proven.

One CLI/MCP tool response uses a single SQLite read transaction. Runtime attachments have their own database snapshots; no atomic cross-database commit is claimed. Direct and return flow labels describe static paths, not simultaneous value equality. A derived relation is not proof of inequality. All path feasibility remains structural until a sound value-versioned proof is available.

## Agent profile discovery (v1 target)

`atto-index agent-profile` and the typed zero-argument MCP tool `atto_index_agent_profile` return the same catalog and pinned upstream provenance. See [AGENT_PROFILE_V1.md](AGENT_PROFILE_V1.md). Neither evaluates workspace compliance; both report `NOT_VERIFIED`. The catalog is local and does not open project files. The catalog and the new `atto-index agent-validate ENTRIES_JSON` / `atto_index_agent_validate` tool (argument `entries`, an array of [key, boolean] pairs) bypass database and auto-refresh. Validation classifies configuration only; both STRICT and CUSTOM remain NOT_VERIFIED. Other queries retain the configured refresh side effects.

Agent evidence: `atto-index agent-evidence STATIC_DB REQUEST_JSON [RUNTIME_DB]` and `atto_index_agent_evidence` correlate declared receipt identity against an existing snapshot without auto-refresh. See [AGENT_EVIDENCE_V1.md](AGENT_EVIDENCE_V1.md). No compliance or merge authorization.

`atto-index agent-diagnostics REQUEST_JSON` / `atto_index_agent_diagnostics` inspect source-bound declared diagnostics without an index or compiler invocation. See [AGENT_DIAGNOSTICS_V1.md](AGENT_DIAGNOSTICS_V1.md).

`atto-index agent-edit-preview REQUEST_JSON` / `atto_index_agent_edit_preview` previews byte-bound caller-proposed diagnostic repairs in memory. See [AGENT_EDIT_PREVIEW_V1.md](AGENT_EDIT_PREVIEW_V1.md). No semantic or apply authority.

`atto-index agent-edit-recheck REQUEST_JSON` / `atto_index_agent_edit_recheck` correlate a declared compiler recheck receipt with the recomputed exact proposal. No compiler execution via MCP, source writes, or compliance certification.

`atto-index agent-edit-observation REQUEST_JSON` / `atto_index_agent_edit_observation` correlate a separately obtained local observation with expected digests and exact recheck; no compiler execution or attestation authority.

`atto-index agent-scalar-rewrite REQUEST_JSON` / `atto_index_agent_scalar_rewrite`: correlate declared closed scalar accepted-to-accepted comparison. See [AGENT_SCALAR_REWRITE_V1.md](AGENT_SCALAR_REWRITE_V1.md). No proof or mutation authority.

`atto-index agent-scalar-runtime REQUEST_JSON` / `atto_index_agent_scalar_runtime` correlate declared scalar runtime witnesses with exact comparison artifacts and separate outcome expectations. No runtime execution or attestation authority.

`atto-index agent-scalar-call-footprint REQUEST_JSON` / `atto_index_agent_scalar_call_footprint`: correlate declared resolved scalar calls and recompute syntactic hazard closure.
## Escape graph explanations (experimental; asserted sidecars only)

- MCP: `atto_index_escape_explain(owner, allocation_id, boundary)`
- AQL: `call atto_index_escape_explain`, then `owner = "..."`,
  `allocation_id = "<64 lowercase hex>"`, and
  `boundary = "return|longer_lived_store|suspension|actor_task|foreign|unknown|deferred"`.
- CLI: `atto-index escape OWNER ALLOCATION_ID BOUNDARY`

The sidecar must have been published by an embedding library caller for the
current SQLite fact/dependency snapshot. The query returns one of
`MAY_ESCAPE` with a stable-ID retention path, `UNKNOWN` for partial coverage,
or `NO_KNOWN_PATH` for that bit in the supplied graph. Every result says
`placement_authorized: false`. No sidecar, stale owner, invalid certificate
or old generation is an error, not `NO_ESCAPE`.

The graph is still asserted input, not a compiler-native producer. The
sidecar serializer is proposed, library publication is experimental, and
there is no automatic sidecar GC or CLI publication command. No query result
proves feasible execution or safe stack placement.
## Stdio MCP session contract

The server starts in a new session. Send an `initialize` request with
protocolVersion, capabilities, and clientInfo (name and version), then
`notifications/initialized` without an ID. Tool discovery and calls become
available only after that handshake. Ping is allowed throughout. Duplicate
initialization and requests using notification method names are rejected.
An early initialized notification does not advance a new session.
Request IDs must be strings or integers; parameters, when supplied, are objects.
End the session by closing the stdio input.

This is an admission boundary, not client authentication or subprocess
cancellation. An opted-in refresh or PR analysis can still execute the configured
compiler; the synchronous transport cannot interrupt a running tool.
The wire limit includes the JSON-RPC envelope, text and structured results,
escaping, error messages and the final newline (256 KiB). Requests are limited
to 64 KiB including the newline. Tool schema limits are admission bounds,
not process-wide resource guarantees.

### Query execution limits

Public typed query dispatch (MCP, CLI, and both AQL adapters) owns
one SQLite progress budget (2,000 callbacks at a 1,000-instruction
interval, with a two-second elapsed-time threshold). AQL adapters
resolve to a typed leaf before the scope opens; they do not install a
second progress hook. A recorded interruption or late completion rejects
the result even if an inner query suppressed the SQL error.
The callback is reset on scope exit.

The path, lineage, slice, and effects graph worklists admit at most
4,096 pending entries; exceeding the pending or initial seed limit
returns an error, not a silently incomplete answer. This shared graph
limit also applies to CLI queries using these routines.

Call-tree, lineage, slice and effect traversal additionally limit each
retained identity set to 4,096 distinct entries. Slice statement
locations and added control seeds use the same ceiling. Duplicate
identities do not consume additional slots. New entries beyond capacity
return an explicit error without changing the set. These are per-set
cardinality bounds, not aggregate byte or allocation limits.

The common typed row materializer and local read-only SQL lane also
enforce per-statement ceilings of 16,384 rows, 256 columns, 1 MiB per
text cell and 8 MiB of conservative logical charge. Text is charged at
three times its raw byte length to allow lossy UTF-8 conversion; row
and field overhead and column names are charged separately. This is
not actual allocator accounting. The full row is checked before copying
its values. Budget errors in graph coverage and actor label queries
propagate instead of being suppressed.

The shared synchronous typed query dispatch additionally enforces a 32 MiB
cumulative logical charge across statements that use the shared row
materializer. Exhaustion is sticky until request scope exit, even if
an inner caller ignores the error. Scopes cannot nest and reset on
ordinary completion or unwind. Coverage manifest, map pagination,
site pagination, binding and exact candidate collectors use the same
pre-copy accounting and preserve their typed SQLite decoders. The
manifest now has a 16,384-row ceiling plus the logical charge limit;
large manifests fail closed instead of returning a partial digest.
Pinned PR snapshot, delta, candidate and affected-sites reports also
share one 32 MiB logical charge per report, including reads across
multiple independent databases. The affected-sites inventory uses the
same 16,384-row and 8 MiB statement ceilings; oversize inventories
fail closed. Snapshot reads have a per-database cooperative SQL budget;
these are not a single wall-clock deadline across all databases.
Compiler refresh and external Git/compiler PR execution remain outside
this counter.

These are cooperative limits, not a hard process deadline or a memory
quota. SQLite setup, filesystem work, refresh, compiler/PR subprocesses,
SQLite internal allocations and aggregate Rust allocations across
statements still require separate containment. 

Compiler identity probes, refresh compilation and PR-analysis compilation
use the direct-child watchdog documented in STORE.md. The reader permit
ceiling is process-wide; a descendant-held pipe may retain a permit.
No descendant cleanup, hard memory quota or total-request deadline is claimed.
