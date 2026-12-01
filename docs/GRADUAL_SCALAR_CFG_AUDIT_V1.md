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
