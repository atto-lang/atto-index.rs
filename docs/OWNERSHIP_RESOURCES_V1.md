# Ownership and resource indexing (draft proposal)

Status: **design note.** The release contract
(atto-spec `architecture/atto-index-release-v1.md`) mandates ownership facts:
"moves, borrows, loans, aliases, allocation/cleanup, actor transfer and isolation
boundaries". Facts v1 covers part of this today; this note maps what is missing
and where each piece should land.

## What exists today

- Facts v1 flow relations include `MOVE`/`BORROW` and `SENT_AS` (actor message
  payload transfer), with `guard` context.
- AttoIndex queries expose actors, handlers, spawners and state fields
  (`docs/QUERIES.md`), giving actor ownership boundaries at message granularity.
- atto-borrow-checker.rs owns the deep analysis: typed-MIR loans, cleanup
  obligations and cancellation lifecycle (open PRs #111-#117: cleanup lowering
  obligations bound to typed MIR, resource generation identity, cleanup ledger
  replay).

## Gaps

| Required fact | Today |
| --- | --- |
| Moves / borrows | Partial: present as flow relations, no loan-region identity |
| Lifetimes / borrow regions | Missing from the facts contract |
| Allocation sites | Missing (no `alloc` record) |
| Cleanup obligations | Missing from facts; modeled in borrow-checker PRs |
| Actor ownership / transfer | Partial: send/spawn edges exist, no ownership-transfer edge kind |

## Proposal

1. Add optional additive fact records, versioned independently of the core
   contract: `loan` (region id, owner, scope span), `alloc` (site, type, arena
   where modeled) and `cleanup` (obligation id, bound resource, disposition
   edge to the handler that satisfies it).
2. Extend flow relations with an explicit `TRANSFERRED` kind for ownership moves
   across actor message boundaries, distinct from `SENT_AS` payload copying.
3. Borrow-checker output joins by semantic ID and exact build, the same join
   discipline AttoCoverage uses; the index stores facts, the borrow checker
   remains the authority on obligation discharge.
4. Incremental rule: a signature-only edit invalidates loan/cleanup regions of
   that function and its callers' transfer edges only.

## Evidence and next steps

No producer spike yet. First step: emit `alloc` and `cleanup` for one
allocation-heavy unit from the borrow-checker's typed MIR and check the join
against AttoIndex static facts on the same exact build. No completeness claim
until that comparison has been executed.