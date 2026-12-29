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

## Portable agent evidence handoff (proposed)

An external specialist may exchange evidence with another agent, but it
cannot grant itself authority by returning a result labelled PROVEN. This
extends #122's diagnostic agent-profile receipts and does not duplicate that
catalog, #196's ontology IR or #51's producer inventory. Coordinate the
execution side with atto-co/atto-external-mcp-server.rs#96.

Define an exact, versioned context identity over the source tree and source
bytes, compiler binary/configuration and backend/target, static snapshot and
manifest, obligation identity and statement digest, checker version/config
and assumptions, and the coverage scope. Use a canonical schema and
domain-separated SHA-256; the byte profile must be agreed before a wire API
is advertised. Do not substitute a declared context hash for an independent
expected identity. The checker receipt additionally binds the certificate
bytes and actual execution result. Signed or locally authenticated receipts
are an input to a trusted verifier, not proof of theorem truth by themselves.

The previous proposed tables and tools are discovery only until these gates
exist. Keep external declarations, runtime observations, compiler results,
bounded-model results and independently checked proof results distinct.
Only a trusted checker of the exact matching artifact, current context and
full stated obligation may support a PROVEN classification **within its
explicit assumptions**. A bounded model may support a separately labelled
bounded claim, never a universal one. Failure, missing proof bytes, stale
scope, unexecuted/unknown checker, partial coverage and conflicting facts
remain explicit; do not turn them into success. Never infer capabilities,
tool access, automatic patch application or merge authorization from the
proof classification. Store externally advertised agent metadata separately
from compiler-owned facts, and return only approved bounded envelopes to
the hosted MCP service; no raw SQLite or cross-tenant cache.

The initial host model `formal/agent_evidence_admission.smt2` abstracts the
entire context as a 256-bit digest. It checks exact independently expected
context and certificate binding, trusted execution, result, scope completeness
and bounded/unbounded separation. Expected output: six UNSAT safety queries
then four SAT positive/negative controls. Actual local libz3 execution
matched. This is only an admission predicate model, **not** a proof of hash
collision resistance, authentication, checker correctness, SQLite transactions
or compiler refinement. Native index CI and real producer/consumer
qualification remain NOT_EXECUTED.

For backend parity, require separate receipts for Java JVM and Native,
LLVM, Wasm, .NET Native AOT, Forge, Cranelift, Rust, JS, HDL; a shared
source-only report or a proof about one backend cannot promote another.
Keep guest execution and host metadata validation distinct, and require
matching semantic obligation identities and explicit unsupported cells.
