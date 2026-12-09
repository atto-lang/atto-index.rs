# AI-agent semantic intelligence: integration roadmap

Status: proposed integration plan, not a release claim. Prefer finishing the existing stacks over competing stores or schemas. Every query must preserve source/compiler/snapshot identity, explicit gaps and the distinction between structural candidates, observed execution and independently checked proofs.

| Priority | Workstream | Existing integration lane | Next acceptance evidence |
|---|---|---|---|
| P0 | Nine-backend compiler facts | #42/#51; main parity-source and declaration parity | Exact-head producer builds, source-bound fixtures, all 36 unordered backend pairs; compare by admitted feature, report missing/partial independently; no empty/rejected-stream credit |
| P0 | Versioned SSA def-use | #59/#64/#95 | Checked source-bound values, phi predecessor slots, dominance, mutation versions, invocation boundaries; independently verify cycles and parallel edges |
| P0 | Happy/unhappy paths | #121/#151/#152/#153 | Snapshot-pinned structural summaries, separate throw/raise/Err histories, normal/error/propagation/panic/cancel terminals; actual compiler path producer and nominal error obligations |
| P0 | Linked-package freshness | #36/#134/#136/#145 | Compiler-issued positive and negative lookup dependencies, dimension fingerprints, transactional fixed-point refresh, clean-build equivalence, unaffected-row retention |
| P1 | Error propagation and cleanup | #121/#146-#150/#153 | Preserve nominal origin/handler identity and resource states at every exit; incomplete graph cannot prove discharge |
| P1 | Ownership/lifetimes | #99/#124/#128/#146-#150 | Source-bound ownership events, loans and expiry, cleanup coverage; fail closed for unmodeled constructs |
| P1 | Proof certificates | #59/#64 and proof_reference | Independent certificate verification bound to exact source/IR/assumptions/tool identity; reject invalid or stale proof |
| P1 | Semantic multi-agent merges | #27/#33/#43 | Exact ancestor/base/head/candidate identities, union dependency impact, unresolved conflicts surfaced, no automatic authorization |
| P1 | Regression test selection | #33/#40 | Exact runtime-map/static-manifest join, prioritize changed sites and dependencies; no test exclusion until coverage completeness is established |
| P2 | Runtime trace/heap correlation | #40 and atto-coverage.rs | Versioned build/routine/site/actor-generation IDs; distinguish trace loss, stale map and observed allocation evidence |
| P2 | PostgreSQL sync | #98/#105/#107/#109/#134/#136 | Operator-selected URI, authenticated destination/tenant and source authorization, CAS and rollback, actual PostgreSQL execution; offline SQLite remains authoritative locally |
| P2 | Semantic history | #33/#39 | Revision-bound declaration fingerprints, explicit identity changes and historical queries, no stable-ID claim across arbitrary edits |
| P2 | AI productivity measurement | #122 agent-profile discovery | Frozen tasks and paired agent runs with/without index, compare correctness, time, tokens, tool calls and cost; report failures and uncertainty |

## Channel-aware path witnesses (#153 follow-up)

The existing coarse path witness is retained. The new `path_channel_witnesses` operation on `atto_index_error_flow` requires the same generation, graph digest, declaration key, boundary and path wire digest. It returns one shortest structural witness for each reachable terminal-outcome/channel-set pair, using the product of node identity and a three-bit set of encountered THROW, RAISE and ERR channels. Zero means no recoverable channel encountered. This is neither event order, multiplicity, individual error identity nor obligation discharge. The maximum product graph has 32,768 states and 262,144 edges under existing wire limits. The 1–128 node display bound omits overlong witnesses rather than returning a misleading prefix. Existing query response byte limit remains in force; no completeness, feasibility or proof claim.

Rust unit and actual CLI/MCP tests are authored on this branch; not executed locally (no Cargo/rustc). A separate source-free Node 22 model compared breadth-first shortest witness sets to repeated independent distance relaxation over all three-node graphs with each node either an arbitrary nonempty outgoing subset and one of four event tags, or one of three terminals; two boundary types. Observed 59,582 graph/boundary combinations, 246,326 reachable product states, 14,502 shortest-witness comparisons and 2,832 witnesses exceeding a two-node display budget, no disagreements. This is bounded algorithm evidence only, not compiled Rust, SQLite/MCP execution, producer correspondence or proof of error handling. No private source export.

## Release discipline

No backend is qualified merely because it emits similar facts. Separate claimed feature coverage, exact compiler identity and executed conformance evidence. No negative reachability or safety conclusion from partial inventories. No auto-merge, secret export or remote sync authorization inferred from an index result. Run Rust-native exact-head tests and record actual steps; zero-step/no-runner remains NOT_EXECUTED.

## Selected recoverable event witnesses

The path snapshot now enumerates wire-local recoverable event nodes and channels. `path_event_witnesses` selects one such node under the same generation, declaration, boundary, graph and wire digest pins. It preserves separate same-channel origins, emits one shortest structural witness per reachable terminal outcome containing that event, rejects non-event and out-of-range nodes, and omits witnesses exceeding the display budget. The event identity is not a nominal error type, lexical source site, dynamic invocation, proof of feasibility or discharge. An empty candidate list is not evidence of absence. Next: source-bound typed error identities, handler matching and obligation-conservation verification.

The independent source-free model `formal/selected_event_witness_reference.mjs` ran under native Node v22.16.0. Its Git blob `a7f33e461397559d8da453455d55a54cad4c7172` matches the executed local file. Compared product-state BFS against Floyd-Warshall distances through the selected event: 16,000 graph/boundary cases, 16,800 selected-event queries, 3,240 shortest witnesses, 1,344 witnesses longer than two nodes, 13,680 queries with no candidate terminal, zero disagreements. This does not execute the Rust implementation, storage or MCP. Rust tests authored, no local cargo/rustc. No private source transfer.


## Single-invocation obligation conservation reference

The new Rust library module `error_obligation_reference` is an isolated host-only reference for the next error-flow stage. Up to four declared obligation slots represent distinct one-shot occurrences, even if channel and nominal identity are equal. A slot advances Fresh → Pending (issue) → Claimed (explicit exact channel and nominal digest match) → Discharged (explicit action). Claiming never discharges; an invalid transition reports a finding and stops that modeled branch. This is a restricted exact-equality model, not the language's complete catch/recover semantics. Recurring issuance at the same slot requires richer occurrence identity and remains unsupported.

At a return or error response the analyzer reports outstanding obligations; at an explicit callable transfer it requires precisely the selected slot to be live. Closed transfer is forbidden in the model. Panic, cancellation and unknown cleanup remain explicit findings. Reachability uses the full node/state product, and cycle detection uses the reachable product graph. Budgets: 256 graph nodes, 1,024 edges, four slots, at most 65,536 product states and 262,144 product edges. Every response is incomplete and has no proof authority. These are candidate findings over supplied graph facts; invalid or missing producer facts must never become safety certificates.

Executed independent native Node 22.16.0 transition/vector model (`formal/error_obligation_reference.mjs`, blob 361fe09d4f74071c1094e747e683e8e3f326e680): 6,144 state/action checks (1,792 admitted, 4,352 denied), 5,376 unrelated-slot comparisons, and 2,048 boundary-transfer checks (64 candidate transfers, 1,024 closed-boundary cases, 1,792 cases with other live obligations); zero disagreements. Executed local libz3 model (`formal/error_obligation_conservation.smt2`, blob 03b0adec7d0567ca6be185de36f28297815165e1): seven UNSAT invariant-negation checks and two SAT controls. Both committed blobs match the executed files. These checks concern abstract transitions, not Rust implementation refinement or graph traversal.

Five Rust tests authored, including packed-state isolation, separate same-type origins, invalid claims/reissuance, boundary transfer, cycles and malformed unreachable nodes. No native Rust execution available locally. No schema, persistence, CLI/MCP or compiler producer change in this slice; integrate only after source-bound nominal identities, typed handler selection, explicit discharge and cleanup evidence, independent graph validation and exact-head CI. No private-source transfer.
