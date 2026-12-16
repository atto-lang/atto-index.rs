# Independent gradual scalar CFG audit

This host-only diagnostic consumes the existing `atto-index-scalar-cfg-v1` normal-flow scalar SSA protocol. It is intentionally separate from proof admission and the production compiler's runtime semantics. It uses the existing independent structural verifier before any arithmetic analysis, and BigInt interval arithmetic as an independent cross-check of the Rust reference rather than a second language contract.

```sh
attoc --index-cfg-v1 input.atto logical/input.atto > cfg.json
node tools/gradual-scalar-audit.mjs cfg.json input.atto selected_callable
```

The consumer checks the exact source SHA-256 claimed by the producer against the supplied bytes, bounds file and graph sizes, checks types/definitions/dominance, and reports candidate safety or unknown using the compiler's SSA operation and operand IDs. It never reports a certified proof, strict admission or check removal. Unvalidated contradiction, joins, loops and opaque calls yield unsupported for the selected callable. The source pin and raw CFG digest are consistency checks, not producer authentication or source-to-code correspondence. The JSON reader is diagnostic only, not a canonical authenticated receipt parser.

Interop plan: Rust #937 currently emits selected-callable reports; the generic consumer accepts the shared CFG wire protocol from Rust, LLVM, Java, JS, .NET, Cranelift and other independent producers when available. Compare only obligations within their jointly admitted exact-source profile; differing SSA IDs are not semantic divergence. Java #2152 explicitly does not yet admit arithmetic; JS #404 is straight-line only; Cranelift #300 has authored arithmetic projection. Unsupported and unexecuted are separate from proven. AttoIndex #59/#64 structural work and conformance #798 six-producer direct-call work are complementary, not replaced. Compiler and guest evidence remains NOT_EXECUTED for this change.

Local reference validation: exact fetched checker, audit and test module bodies executed in V8 with imports and assertion calls rewired; 324 concrete i64 arithmetic comparisons and nine branch/negative controls passed. This is synthetic model evidence, not native Node CLI or compiler execution. Exact-head Node workflow is required.

## Independent comparison with the Rust compiler audit

From an admitted Rust compiler build containing #937, run all three commands on the same unchanged source and logical unit:

```sh
attoc --index-cfg-v1 input.atto logical/input.atto > cfg.json
attoc --verify-audit-scalar-v1 input.atto logical/input.atto calculate > report.json
attoc input.atto -o guest.wasm
node tools/gradual-scalar-audit.mjs --compare-rust cfg.json input.atto calculate report.json guest.wasm
```

The optional comparison mode requires the Rust producer profile, matching source/unit/selector, and the exact audit policy and evidence labels. It checks the physical CFG payload digest (removing exactly the one CLI LF delimiter), records the raw transport digest separately, and checks the supplied Wasm artifact digest. All files remain bounded to 1 MiB. It compares the full independent model obligation inventory by immutable SSA identity, including operation, operands, block, result and disposition; order alone is immaterial. Duplicate, missing, extra, changed or promoted obligations and inconsistent unsupported reasons fail. No successful comparison authorizes check removal or claims that the Wasm ran, that its source correspondence is authenticated, or that a compiler is release-qualified.

Validation: exact fetched model/checker/test module bodies executed with import/assertion and JSON-only structuredClone shims: 324 arithmetic comparisons, 9 branch/negative controls, 15 agreement/tampering controls. Six real CLI process controls are authored for source/size/transport/guest-digest behavior using synthetic artifacts; no actual producer-pair run yet. Rust #937's prior exact-head compiled guest evidence is independent, not a comparison receipt. The original AttoIndex workflow and rerun had zero runner steps; no private source transfer.

## Live Rust and JavaScript parity (opt-in)

Run from the AttoIndex checkout with explicitly supplied trusted local compiler installations (Rust #943 + symmetric follow-up #937 and JS #404):

```sh
node tools/gradual-scalar-live-parity.mjs /absolute/attoc /absolute/oreslang-jsc.mjs
```

Three exact-source dynamic-operand addition/subtraction/multiplication fixtures match the positive source forms in LLVM #1237. The harness invokes each actual producer, verifies the same source digest/unit, independently analyzes `calculate`, requires the corresponding unknown arithmetic obligation with ordered argument identities, compares the Rust compiler report with the independent model and exact guest digest, and runs the actual Wasm and ESM in separate time-bounded child processes. Each guest must return 42. Unavailable compilers fail without producing a successful receipt; no mock, alternate compiler, repository fetch, or source export. The emitted receipt is local unattested evidence, not release qualification or check-elision authority. Execute only trusted local compiler installations and their generated fixed scalar guests. Dedicated CI syntax-checks the harness and missing-argument rejection; live compiler-pair execution is NOT_EXECUTED until supplied paths are available.

## First executed pair and LLVM extension

[Run 46553881181](https://github.com/atto-lang/atto-index.rs/actions/runs/46553881181) executed three same-source arithmetic fixtures on Rust 92e4640ade1cb3efcd9d59124ee7705a30b6ce28 (tree 33caec13febff27a6aa78909272751566e71c8fc) and JS 4d943d8f5e42325222e0ab8a0cbb68b96b188f9a (tree e3048d2dec0af9d21bf187698d1c43c4855213d4). Six guests returned 42; three Rust report comparisons agreed with the independent model. The model correctly leaves unconstrained arithmetic unknown. Local unattested evidence, not certified safety or check elision.

The optional LLVM compiler/linker arguments now add the same source CFG checks and actual native linking/execution at -O0 and -O2. The separate triple workflow pins public LLVM #1237 head d83bda4941c162c189291ad363f80b46d2553d9d/tree 88bd73f8acfff3a83d38e8e86e22b33cc8ed74f4. The triple lane targets 12 guest executions; it is NOT_EXECUTED until actual runner logs establish it. Neither workflow transfers private source or introduces credentials. No negative guest parity or full release qualification claimed.

## Executed triple and proposed four-backend gate

[Run 46554975162](https://github.com/atto-lang/atto-index.rs/actions/runs/46554975162), AttoIndex head 6c06e5e836b42db2ba7fa375aef242a4a6864bf4, executed all four fixtures with Rust, JS and LLVM native O0/O2: 16 actual guest executions and four Rust report comparisons. The intermediate-overflow source SHA-256 is `7f1d18d4959efef754424d1884e81a3483a77938a0d5a37b5ea402e49582a0d9`. Rust/JS reported overflow; LLVM terminated with SIGILL at both optimization levels. This is bounded observable failure parity, not equivalent catchable error semantics or certification. The quad workflow additionally pins public Cranelift combined #300/#304 head bf06d38448428f75a667f89f260c57246e2daa92/tree 6738b0558ba559638f182740f7b61ea5b0fea305. It executes the combined CFG/native AOT test and requires exactly four fixture records matching the triple source hashes and checked output/status. Targets 24 guest runs in total. Quad execution is NOT_EXECUTED until logs establish success. No private-source transfer.

## Seven-backend executed selected arithmetic profile

Historical four-backend run [46556778833](https://github.com/atto-lang/atto-index.rs/actions/runs/46556778833) establishes 24 guest executions. The same four source hashes were subsequently witnessed by Java JVM run [46559373883](https://github.com/atto-lang/atto-index.rs/actions/runs/46559373883) (head 7a98f8039c8c7a418bc935c7d80f15827d2028f2/tree f4844a9d69d4b54953ce2fa70fd66d21b8d50bd3, 4 guests), Forge native run [46559373784](https://github.com/atto-lang/atto-index.rs/actions/runs/46559373784) (head 44a1f3f53755f46ad609f5571c4df6ce8af3edf0/tree 9b7d54468f20c198e38548bbeab7840d8f1f95df, 8 shared native executions and 648 boundary calls), and .NET Native AOT run [46558521125](https://github.com/atto-lang/atto-index.rs/actions/runs/46558521125) (head f350c13cafc48cacd5c891ae4cfbcbcae6e373ce/tree feff54b6ad4a294d4e50d8e0a1e37c00bd133fcb, 4 native guests and 4 independent CFG models). These are 40 shared executions across historical pinned trees, not a single release build. Forge native evidence is not attributed to the newer #448 tree. Java evidence is not Native Image. No claim of catchable error parity, zero allocation, general termination, or authority to eliminate runtime checks. All four new jobs had actual runner steps, including SMT run 46559373945. Standalone Wasm repository remains unqualified in this profile.

## Bounded interprocedural SMT audit (experimental)

`formal/gradual_call_smt.mjs` uses the existing independent scalar CFG checker and expands straight-line, integer-only direct calls with fresh invocation-local SSA bindings. It emits bounded SMT-LIB queries for reachability and overflow at each checked add/subtract/multiply, then assumes representability only on the normal continuation. Recursion, control flow, unsupported types/opcodes and excessive expansion reject. A nonreachable normal path is not a proof of safety. Unknown never authorizes changes. Solver results are model-only, not authenticated source proof or check-elision authority.

The exact committed module blob `f47ceb7916fdc1afd7d2f3ce80a3e34486e903c1` and checker blob `fedc5b353aa4a87accb00ac8005d1cc2fda1981b` were exercised in a local JS isolate with six synthetic CFGs (four shared cases, distinct repeated invocations, unconstrained callee). Five malformed/unsupported inputs or transcript controls rejected. The emitted SMT text was reproduced in a local libz3 4.13.3.0 C API replay: 22/22 queries matched expected results. This is not execution of the complete Node subprocess test or actual compiler CFGs. Dedicated `gradual-call-smt.yml` must execute the Node harness with real solver and eight compiler-derived models from pinned public Rust/JS trees. No private transfer, runtime changes or proof-based check elimination.

## Acyclic path-sensitive SMT audit (experimental)

`formal/gradual_path_smt.mjs` (blob `ded1ddfd5645fbca8e12294553d70317d7732358`) extends report-only verification to acyclic typed scalar CFG paths. Each branch gets a separate SMT scope; block parameters take the selected edge's argument values simultaneously. Checks are assumed only after their own reachability and overflow queries. Every path is retained, including contradictory paths; a query on an unreachable path cannot certify safety. Cycles, calls, unsupported opcodes and exhausted budgets reject. No aggregate safe-site assertion or codegen change.

Local JS isolate execution of the exact committed module/checker generated three synthetic CFG scripts. Reproduced emitted SMT text was replayed using installed libz3 4.13.3.0 C API: 18/18 expected statuses. The committed classifier consumed those result sequences, distinguishing a guarded safe decrement, an unsafe unguarded decrement, different join-edge operands, and an unreachable alternative. Two malformed/unsupported CFG controls and ten transcript rejection controls passed in the isolate. The complete Node harness and actual compiler-generated CFG replay remain unexecuted locally; `gradual-path-smt.yml` requires both synthetic and two real Rust guard-spelling fixtures. These are mathematical CFG-model results only, not compiler lowering equivalence, guest execution, authenticated proof certificates or check-elision authority.

## Compiler CFG-derived unit-loop induction (experimental)

`formal/gradual_unit_loop_smt.mjs` (blob `530b396f5e49771576cf2ce30aff2c36c876ea0a`) recognizes exactly the independently verified four-block closed integer loop with a zero initializer, a single header SSA parameter, a nonnegative constant limit, `<` or `!=` comparison, a checked +1 on the backedge, and return of the induction value. It rejects other instructions, changed initializers, negative limits, non-strict guards, incorrect strides, stale backedge arguments and changed return values. The inferred invariant is `0 <= i <= n`; `n-i` is a nonnegative decreasing ranking function on body iterations. Six implication queries and three control queries are generated from the recognized CFG. For zero-trip loops the guard is intentionally unreachable, not a proof of executed body safety.

Local execution: the exact committed JS module and CFG checker (blob `fedc5b353aa4a87accb00ac8005d1cc2fda1981b`) ran in a JS isolate on eight synthetic CFGs (limits 0,1,10,MAX; both guard forms). Six structural mutants and 24 transcript mutants rejected. The emitted SMT template was reproduced in Python and actually executed via local libz3 4.13.3.0 C API: all 72 expected statuses matched, including both zero-trip guard UNSAT controls. This is not the complete Node subprocess harness or actual compiler execution. The new `gradual-unit-loop-smt.yml` requires real solver execution on all synthetic models and two actual pinned Rust compiler-produced loop CFGs. No generic invariant synthesis, memory/alias proof, arbitrary loop body termination, guest execution, authenticated compiler equivalence or check elision is claimed.

## Symbolic immutable loop bound (conditional model)

`formal/gradual_symbolic_loop.smt2` (Git blob `09b2d98717870c31c1bb8e33f8c61c55a249ced7`, SHA-256 `1d685bef30c6a50e7d3ffa37bc6698919920d062ea4e76c6b12f3b26d289224a`) was executed directly through local libz3 4.13.3.0 C API: six UNSAT implications, four SAT weakened-premise controls and three SAT reachability controls. The bound is symbolic across all nonnegative i64 values. `admitSymbolicUnitLoop` recognizes exact carried induction/bound identities, an immutable backedge bound, strict or inequality guard, checked unit increment and correct exit. The exact committed recognizer blob `29063cbca3d31d5851efd03bf48b93beca5d89d1` was exercised with the independent CFG checker in a JS isolate: four synthetic admissions and seven structural rejection controls passed. Every admission explicitly reports caller argument 0 nonnegative precondition as `unproven`, `CONDITIONAL_MODEL_CANDIDATE`, and `check_elision:false`. Hosted replay is added to the existing unit-loop workflow; full Node test subprocess and actual compiler-derived symbolic loop qualification remain pending. This is not a proof of arbitrary loops, alias validity, caller precondition establishment or compiler refinement.
