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
| `related` | target, `up`\|`down`\|`both` | lineage nodes, each with `relation` (`SAME_VALUE`\|`RETURNED_VALUE`\|`DERIVED`) and its edge path |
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
| `contradictory` | the same condition must be both true and false along the path (syntactic check) |
| `OBSERVED` | reserved for runtime evidence from `runtime.sqlite` (atto-coverage) |
| `PROVEN` | reserved for `proofs.sqlite`; never produced by static queries |

A conservative possibility is never reported as proven.
