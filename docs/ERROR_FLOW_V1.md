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

## Invocation-sensitive routing pilot

The Java reference pilot [atto-source.java#2494](https://github.com/atto-lang/atto-source.java/pull/2494) selects the next destination from a hypothetical ordered, single-domain dynamic handler snapshot. A handler key is (invocation, site), so recursive instances of one lexical site cannot be conflated. For static indexing, distinguish finite abstract call-context keys from runtime invocation identities: neither a source location nor a bounded context key authenticates a runtime instance. The producer must supply an admitted context relation and completeness evidence; a caller-provided boolean is not proof. An independently scheduled child has its own boundary; join/await is a separate typed origin in the receiving context, linked to the child outcome, not a lexical caller catch.

For each origin and context, retain ordered eligible candidates, registration and nominal-match evidence, selected destination or uncertainty, and pending obligations. Ordinary throw considers catch/trap across the full current dynamic domain before recover; raise considers recover only; panic, cancellation and host fatal bypass local handlers. An uncertain higher-priority candidate prevents an exact selected handler; a definitely ineligible candidate does not. A trap destination creates a pending Err obligation; a recover candidate is not proof that a callback returns successfully. Keep the original origin key and channel distinct from the new disposition; repeated dynamic failures at one site require separately authenticated occurrence identities for runtime observations.

The Java pilot's exact model blob b1e4539f24f8c5e99b9bc2bbcf35057a1f76144a passed 141,750 bounded local next-destination configurations plus five controls, and rejected five deliberately defective variants. This is reference-model evidence only, not live index ingestion, typed CFG production, cleanup, handler retirement, supervisor generation, guest parity, or recovery proof. Until those exist, report unsupported or UNKNOWN rather than EXACT/PROVEN.

## Cleanup and recovery witness edges (reference pilot)

[Java #2494](https://github.com/atto-lang/atto-source.java/pull/2494) now checks hypothetical cleanup/recovery transcripts in addition to next-destination selection. For a future versioned typed-CFG producer, retain the explicit exited-scope cleanup plan (registration order and YES/NO/UNKNOWN eligibility), observed cleanup events (execution order, registration occurrence ID, outcome), pending failure occurrence before/after each edge, and recovery decisions (selected handler occurrence, delegate/resolve/fail, retirement, postcondition obligation reference). A changed pending failure requires a new route; link that failure causally to the original and carry the retired-handler set and cleanup progress. No re-entering a retired handler. Static abstract sites, registration occurrences, failure occurrences, and runtime authentication are distinct identities; repeated registrations at a single lexical site require occurrence disambiguation. Do not infer these from source text.

A structural checker can reject missing, repeated or out-of-order cleanup, reused failure identities, repeated recovery decisions, and known false postconditions. A valid transcript is NOT an independently verified cleanup/recovery theorem: plans, active registration, postcondition predicates, dispatch snapshot and occurrence authority require separate typed CFG and runtime evidence. Host fatal does not promise completed cleanup. On missing inventory, uncertainty, budget overflow or changed route without reanalysis, keep coverage UNKNOWN. A delegated-out or reroute-required outcome must not become a local terminal success. Do not insert these reference facts into facts-v1 or advertise live CLI/MCP support.

Exact reference Java source blob f0dc210f50c60ed65319f6676270e341cf8f1ba5 passed 5,000 bounded cleanup configurations and 21 targeted controls locally, with six deliberate mutants rejected. The reference verifies one supplied trace, does not enumerate every feasible CFG path or authenticate its producer, and does not return a complete retired-handler/reroute certificate. Compiler-native edges, independent certificate checking and live index ingestion remain NOT_EXECUTED.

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
