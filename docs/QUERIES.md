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
