# Versioned SSA, CFG and def-use indexing (draft proposal)

Status: **design note; no schema change yet.** Facts v1 already carries name-independent
value lineage; explicit versioned CFG and SSA records are proposed here so the
incremental store can version them without breaking existing consumers.

## What exists today

- `flow` records (`docs/FACTS_V1.md`): `fn`, `dst`, `src`, `rel`, `line`, `col`, `guard`.
  Relations include `PASSED_AS`, `PASSED_DERIVED` and `SENT_AS`, giving def-use/value
  lineage that is independent of variable names.
- `guard` records and the `conditions`/`slice`/`paths` queries give branch structure
  and intraprocedural guard chains.
- Open PRs move in this direction: #64 (verified CFG/SSA value slices with phi and
  call boundaries) and #52 (canonical pinned scalar CFG structural fingerprints).
  Neither is merged; this note does not assume either result.

## Gaps this proposal names

1. **No explicit CFG record.** Branch/edge structure is recoverable only from
   guards and sites; there is no first-class block/edge fact with block identity,
   entry/exit edges, or exception edges.
2. **No SSA identity.** Def-use lineage is value-flow based, not versioned-value
   based. Multi-assignment variables and loops cannot be indexed as SSA form.
3. **No versioning of either.** Facts v1 is flat JSONL per unit; a structural change
   to CFG/SSA extraction would silently change query results under the same schema.

## Proposal

Add optional, additive record kinds to the facts contract, each independently
versioned so consumers can admit stores that have them and reject or skip those
that do not:

| Record | Identity | Required fields |
| --- | --- | --- |
| `cfg_block` | `ssa-cfg-v1:<unit>:<fn>:<block-ordinal>` | `fn`, ordinals, terminator kind |
| `cfg_edge` | same scheme + edge ordinal | `from`, `to`, kind (`normal` \| `throw` \| `return`) |
| `ssa_value` | `ssa-cfg-v1:<unit>:<fn>:<version-ordinal>` | `def_site`, `phi_inputs[]`, `uses[]` |

Rules:

- Records are produced from checked compiler information, never text matching
  (the release-contract rule in atto-spec `architecture/atto-index-release-v1.md`).
- A unit that emits no `ssa_value` records is indexed as before; absence is
  explicit, never fabricated.
- Incremental invalidation reuses the existing dependency-fingerprint machinery:
  a body-only edit invalidates that function's blocks and values only.
- Fingerprints for structural queries (#52) and slice verification (#64) should be
  computed over these records once they exist, instead of over source spans.

## Evidence and next steps

No executed measurement yet for block/value counts or query latency. Next step is
a producer spike in atto-source.rs emitting `cfg_block`/`cfg_edge` for one unit,
then reconciling with open PRs #64 and #52 before any schema bump.