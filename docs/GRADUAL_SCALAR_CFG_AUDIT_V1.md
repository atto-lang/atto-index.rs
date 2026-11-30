# Independent gradual scalar CFG audit

This host-only diagnostic consumes the existing `atto-index-scalar-cfg-v1` normal-flow scalar SSA protocol. It is intentionally separate from proof admission and the production compiler's runtime semantics. It uses the existing independent structural verifier before any arithmetic analysis, and BigInt interval arithmetic as an independent cross-check of the Rust reference rather than a second language contract.

```sh
attoc --index-cfg-v1 input.atto logical/input.atto > cfg.json
node tools/gradual-scalar-audit.mjs cfg.json input.atto selected_callable
```

The consumer checks the exact source SHA-256 claimed by the producer against the supplied bytes, bounds file and graph sizes, checks types/definitions/dominance, and reports candidate safety or unknown using the compiler's SSA operation and operand IDs. It never reports a certified proof, strict admission or check removal. Unvalidated contradiction, joins, loops and opaque calls yield unsupported for the selected callable. The source pin and raw CFG digest are consistency checks, not producer authentication or source-to-code correspondence. The JSON reader is diagnostic only, not a canonical authenticated receipt parser.

Interop plan: Rust #937 currently emits selected-callable reports; the generic consumer accepts the shared CFG wire protocol from Rust, LLVM, Java, JS, .NET, Cranelift and other independent producers when available. Compare only obligations within their jointly admitted exact-source profile; differing SSA IDs are not semantic divergence. Java #2152 explicitly does not yet admit arithmetic; JS #404 is straight-line only; Cranelift #300 has authored arithmetic projection. Unsupported and unexecuted are separate from proven. AttoIndex #59/#64 structural work and conformance #798 six-producer direct-call work are complementary, not replaced. Compiler and guest evidence remains NOT_EXECUTED for this change.

Local reference validation: exact fetched checker, audit and test module bodies executed in V8 with imports and assertion calls rewired; 324 concrete i64 arithmetic comparisons and nine branch/negative controls passed. This is synthetic model evidence, not native Node CLI or compiler execution. Exact-head Node workflow is required.
