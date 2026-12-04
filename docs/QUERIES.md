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
