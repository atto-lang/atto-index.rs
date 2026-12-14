# Canonical symbol and error identities (draft proposal)

Status: **design note.** `docs/FACTS_V1.md` states plainly that
"cross-backend identity parity is not established" and that cross-backend stable
overload identity "still requires a common canonical signature contract". This
note scopes that contract for symbols and errors.

## Why identities need to be canonical

The index answers `resolve`, `references`, `related` and `impact` across units and
compilers. If two Tier 1 compilers mint different qnames, overload suffixes or
error identities for the same source, then:

- incremental results depend on which compiler ran last;
- runtime evidence (AttoCoverage maps) cannot join to static facts;
- debugger semantic IDs lose their exact-build meaning.

## Symbol identity

Current state: qname plus build-scoped `~<resolved-index>` suffix for
same-name/arity overloads; duplicate function identities rejected before writes.

Proposed contract:

1. A canonical symbol key is derived from source structure only: owner chain,
   qname, arity, generic signature and parameter types in a declared canonical
   order. Build-scoped suffixes remain for storage but never cross compiler
   boundaries.
2. Every compiler emits the same canonical key for the same checked declaration,
   or emits an explicit `unsupported` fact — never a fabricated one.
3. The key is stable across incremental builds: renaming is a new identity plus
   an optional rename edge, not an in-place mutation.

## Error identity

Atto-spec `spec/07-errors-and-failure.md` requires caught guest error identity to
be preserved (original nominal type, payload, identity). Open PRs #174-#182 build
nominal error occurrence and provenance ledgers. Proposed index-side contract:

1. An error identity is the nominal error type plus its declaration site, not a
   diagnostic string or message.
2. Occurrences record origin, propagation edges and cleanup causality, so
   unhappy-path queries (#59) join across functions and compilers.
3. Two compilers reporting the same source must agree on error identity even when
   their internal diagnostic ordering differs.

## Verification

Parity is proven only by compiling the same fixture corpus with two Tier 1
compilers and comparing identity sets — the release test matrix already requires
this for common source facts. No parity claim here until that comparison has
actually been executed and recorded.