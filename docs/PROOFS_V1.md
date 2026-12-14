# Proof-aware MCP interface: `proofs.sqlite` (draft proposal)

Status: **design note.** `docs/QUERIES.md` already reserves the `PROVEN`
certainty level for `proofs.sqlite`, and the README lists `proofs.sqlite` as
planned and ATTACHed as `proofs.*`. This note gives that planned database a
minimal shape and the MCP tools that should read it.

## Today

- Static queries report `EXACT` / `MAY` / `UNKNOWN` and never `PROVEN`.
- The MCP server (open PR #129 hardens stdio admission; #122 exposes the Atto
  Agent Profile v1 through CLI and MCP) answers structure, lineage, effects,
  actors, impact and context questions.
- Verification artifacts exist elsewhere: SMT models in atto-spec and
  atto-platform-conformance, formal directories in the debugger/profiler/borrow
  checker repos. None is joined to the index.

## Proposed `proofs.sqlite` v1

Three tables, written by a verification runner (not by `atto-index update`),
joined to static facts by semantic ID and exact build identity:

| Table | Key fields | Meaning |
| --- | --- | --- |
| `obligation` | `id`, `kind` (`safety` \| `termination` \| `resource` \| `parity`), `target_qname`, `build_manifest_sha256`, `status` (`discharged` \| `open` \| `rejected`) | a safety obligation the compiler or a proof pass generated |
| `proof` | `obligation_id`, `tool`, `tool_version`, `result`, `evidence_ref` | the actual check result; `result` distinguishes proved / bounded-model / counterexample |
| `counterexample` | `proof_id`, `trace_json`, `witness_span` | the failing witness when a proof is refuted |

Rules, mirroring the existing store discipline:

- Transactional publication and stale-writer rejection, same as `static.sqlite`.
- A proof row names its exact build manifest; a stale manifest leaves the
  obligation `open`, never silently discharged.
- Bounded-model results report their bound. A finite model is not a universal
  claim (the org-wide evidence rule).

## MCP tools

Read-only additions to the existing server, same admission rules as #129:

| Tool | Returns |
| --- | --- |
| `obligations` | per target/package: kind, status, discharging proof or rejection |
| `proof_of` | proof rows + evidence refs for one obligation |
| `counterexamples` | traces for refuted obligations, bounded and paginated |
| `verified_context` | a `context`-style bundle where each claim carries its `PROVEN`/`MAY`/`UNKNOWN` level |

## Evidence and next steps

No runner writes this database yet. First step: import the existing SMT
obligations from one formal directory (atto-spec `formal/`) for one package and
serve `obligations` over MCP against a real database. No "verified" wording in
any answer until a proof row with a named tool and executed result backs it.