# Exceptional control-flow index v1 — design proposal

**TARGET / NOT_EXECUTED**. Companion to atto-spec checked error regions; builds on FACTS_V1, STORE, QUERIES, existing proof reference and open #59/#64 CFG/SSA work, #40 runtime fault localization, #39 retention. Do not change facts-v1's closed record-kind decoder. Negotiate a new sidecar schema (atto-index-error-flow-v1) with independent transactional admission, or a separately versioned facts-v2; no hidden compatibility fallback. Existing v1 only consumers must report error analysis unavailable. This proposal does not implement live CLI/MCP or claim producer completeness.

## Semantic graph
Compiler-resolved typed facts only; no parsing source text in index. Qualify all IDs by unit/function and build; use compiler site key + CFG block/instruction and context identity, not line alone. Positions are display hints; missing positions stay unknown.
* origin: id, site, channel (throw/raise/panic/err/none/cancel/host_fatal), nominal error type or explicit unknown, guard predicate, direct/intrinsic/callee/latent provenance.
* handler: id, kind (catch/trap/recover/result_match/task_join/supervisor/root), matched nominal types, protected dynamic context, registration condition and priority. Result match does not catch throw. Host fatal is excluded from guest reliability claim.
* route: source, target, channel before/after, guard, call/return context, certainty EXACT/MAY/UNKNOWN, cleanup IDs ordered, outcome and originating error identity. Conversion by trap creates a live Err obligation. Handler failure is a new origin linked causally to the original. Panic never lands on an actor-local handler. Distinguish possible vs proven feasible.
* obligation: region ID, entry/exits, property (route total/local handled/effect bound/cleanup/recovery/atomic/retry/liveness/lowering), required conditions and fault model; status UNPROVEN/PROVEN/REFUTED/UNKNOWN/NOT_APPLICABLE; witness or counterexample.
* completeness: per region and producer, explicit unknowns, rejected units, missing call targets, analysis budget/truncation, source position availability. Reject duplicate IDs, dangling or invalid cross-unit links, invalid channel transitions and proof receipts for a different snapshot. Missing inventory must not be treated as zero failures.

## Proposed typed CLI and MCP surface (not shipped)
| CLI | MCP | Answer |
| --- | --- | --- |
| error-origins TARGET | atto_index_error_origins | Direct and transitive failures at site/function/region |
| error-destinations TARGET | atto_index_error_destinations | Ordered possible routes with guards, cleanup, handler, final disposition |
| error-sources HANDLER | atto_index_error_sources | Reverse origins and call chains, including handler failure |
| error-escapes TARGET | atto_index_error_escapes | Separate declared, inferred and unknown escaping channels |
| error-coverage TARGET | atto_index_error_coverage | Per-origin route totality and local-handled obligations; no misleading percentage |
| recovery-proof TARGET | atto_index_recovery_proof | Proof status, assumptions, invalidated obligations, witness/counterexample |
| error-impact BASE HEAD | atto_index_error_impact | New escapes, removed handlers, changed matching, cleanup/proof invalidation |

Resolve ranges to explicit compiler sites; report ambiguous/unmapped targets and never approximate an exact proof from a line. Scope by bounded query parameters, stable deterministic ordering, cycle detection, explicit truncation (unknown not proof). No raw SQL via MCP, no writes or executing guest code in these queries. Include source/target snapshot, compiler and dependency fingerprints, supported subset, route certainty and proof evidence in all results. Caller context or unknown external callers must not be collapsed into one exact destination.

## Coverage semantics
Two independent questions: (1) is every modeled failure disposed of under policy? (2) did it recover locally with state/resource postconditions? A declared escape or supervisor termination may satisfy (1) but never automatically (2). A caught error converted into Result is an intermediate obligation. Error-free means complete admitted origin inventory with proof of absence, not empty rows. A structural path, even EXACT edge certainty, is not a feasibility certificate. A route may cycle; liveness needs a separate termination proof. Incomplete or invalid producer/graph/receipt => UNKNOWN and strict gate fails. No percentages over unknown denominators.

Example intended result: site write_payment/2/site/8 -> throw TimeoutError -> cleanup transaction guard -> catch at caller site/12 -> retry (requires idempotency receipt) -> exhaustion returns Err -> caller match. Route disposition may be covered while recovery liveness is UNPROVEN. A reverse query from catch lists all origins and guards; new API errors trigger PR impact.

## Storage and evidence
Normalize origins/handlers/edges/obligations and region membership by qualified key. Index origin and target separately; unit replacement and graph/dependency invalidation transactional; linked package reanalysis fixed point. Use existing read-snapshot/manifest infrastructure plus actual fact-stream digest and dependency/config digest; proof receipt also binds checker/version, target, typed CFG and error graph digests, proposition, assumptions and certificate. Independently check certificate before PROVEN, never trust producer label. Static, observed runtime, and proof stores distinct; compare manifests before cross-store joins. No raw private source export, no guest runtime linkage. Runtime fault-localization #40 is complementary evidence, not proof. Build on #59/#64 typed CFG rather than duplicating verifier.

## Implementation phases
1. Reference model tests for routing and fail-closed coverage; no producer integration.
2. Reconcile versioned schema with CFG verifier and producer identity; negative ingestion tests and atomic replacement.
3. Rust/Java pilot compiler-native exceptional facts; same-byte differential fixture with positions explicitly qualified; introduce LLVM/.NET and remaining applicable producers only with exact guest evidence.
4. Indexed forward/reverse queries, SCC-aware caller summaries, bounded CLI/MCP/AQL, dependency invalidation and PR impact.
5. Independent solver/checker receipt ingestion, fault injection and mutation tests; qualify target-specific coverage; never claim all failures recovered.
