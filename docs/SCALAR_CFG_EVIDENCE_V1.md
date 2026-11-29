# Scalar CFG evidence v1 (pilot)

The .NET compiler's proposed --index-cfg-v1 mode (atto-source.net #452) projects a verified normal-flow scalar SSA module. This checker validates a supplied graph independently; it is not a proof that the producer faithfully lowered source, and it does not authenticate the producer or the source digest. The external qualification must independently hash source bytes and pin the compiler tree. The schema is separate from facts-v1. No guest changes.

Check the exact receipt using Node: import verifyScalarCfg from the exported named function in formal/scalar_cfg_checker.mjs; parse the bounded JSON file and pass its object to the function. The intended callers enforce a raw receipt size limit before parsing. Run node formal/scalar_cfg_checker_test.mjs for standalone tests.

The checker covers closed int/bool normal-flow SSA, dense definitions, types, branch conditions, call signatures, edge arity and argument types, same-block definition order, reachability and dominance (deletion-reachability algorithm). Unsupported opcodes and terminators reject. It intentionally excludes ownership/loans, exceptional edges (including implicit checked-arithmetic traps), native lowering, scheduler correctness, and runtime/zero-GC guarantees. It does not enforce argument definition uniqueness, termination, or full language semantics. No actual .NET receipt has been executed yet.

Standalone execution: positive graph (2 functions, 5 blocks, 8 definitions, 10 uses, 4 edges), 16 invalid graph mutations rejected, exhaustive dominance comparisons for 256 reachable directed three-node graphs (2304 pairs).
