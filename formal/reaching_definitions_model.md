# Bounded reaching definitions reference

Run `node formal/reaching_definitions_model.mjs`.

Scope: three blocks, two scalar parameter bindings, six possible control edges (entry has no incoming edge), zero/one/two writes per block, read-before and read-after observation points. All 64 graph configurations and 64 write inventories are checked. Explicit path-state exploration closes cycles at the finite state fixed point and is independent of the GEN/KILL union algorithm. Five weakened algorithms must have counterexamples. No path-condition feasibility, aliasing, effects, exceptional edges, concurrency, or full SSA compiler proof is claimed. This is a separate reference from the structural SSA verifier #59; it does not authorize test exclusion, cache reuse, or merge qualification.

Observed reference result: `{"worlds":4096,"states":12784,"observations":49152,"maxIterations":4,"witnesses":{"omit-kill":3744,"single-sweep":2060,"include-unreachable":3776,"drop-join-predecessors":2004,"post-write-read":3744},"examples":{"include-unreachable":{"edges":[[],[],[]],"ops":[[],[],[]]},"omit-kill":{"edges":[[],[],[]],"ops":[["x"],[],[]]},"post-write-read":{"edges":[[],[],[]],"ops":[["x"],[],[]]},"single-sweep":{"edges":[[1],[1],[]],"ops":[[],["x"],[]]},"drop-join-predecessors":{"edges":[[1],[1],[]],"ops":[[],["x"],[]]}}}`.
