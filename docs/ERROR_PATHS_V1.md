# Happy-path and unhappy-path indexing (draft proposal)

Status: **design note.** Facts v1 records normal control and data flow well.
Exception, cancellation and cleanup structure — the unhappy paths — is the
largest open area, and several open PRs are building the underlying ledgers.

## What exists today

- `guard` records and `paths`/`conditions` queries cover branch structure on the
  happy path, with `structural` vs `contradictory` feasibility.
- `function` records carry `suspends`, marking suspension points.
- Open PRs build the unhappy-path machinery: #170-#182 nominal error
  responsibility across trap conversion, occurrence ledgers through handoff and
  cancellation, cleanup causality through nested failures, and #182 conditional
  interprocedural throw origins for catch navigation. None merged; this note
  assumes none of their results yet.

## Gaps

1. No fact kind distinguishes a throw/raise site from a normal call that returns
   an error value; `paths` cannot today answer "which unhappy paths reach this
   catch?" as a first-class question.
2. Cancellation edges (CONTROL notices interrupting suspended actors) are not
   recorded; `suspends` marks the point but not the resumption or cancel outcome.
3. Cleanup obligations have no index-side representation (see
   `OWNERSHIP_RESOURCES_V1.md`), so "every allocation on this path is released"
   is unqueryable.

## Proposal

Additive, versioned facts:

| Record | Fields | Meaning |
| --- | --- | --- |
| `raise` | `fn`, `line`, `col`, `error_identity`, `conditional` | a throw/raise site; `conditional` when only some branch outcomes reach it |
| `handler` | `fn`, `line`, `col`, `handles[]` | catch/rescue region and the error identities it admits |
| `cancel` | `fn`, `suspend_point`, `outcome` (`resume` \| `cleanup` \| `restart`) | cancellation disposition at a suspension point |

Query side: extend `paths` with a `via` filter (`throws`, `catches`, `cancels`)
so an agent can ask for all paths where an error raised in a callee is handled,
and mark feasibility with the existing vocabulary — a path through an unmodeled
cleanup stays `MAY`, never `EXACT`.

## Evidence and next steps

The error-ledger PRs above are the dependency. Once one merges, emit `raise` and
`handler` for its fixture corpus and verify that replayed structural paths agree
with the ledger. No path-completeness claim until then: bounded absence of an
error path is not a proof that the error cannot occur.