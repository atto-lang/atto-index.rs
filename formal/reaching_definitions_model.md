# Bounded reaching definitions reference

Run `node formal/reaching_definitions_model.mjs`.

Scope: three blocks, two scalar parameter bindings, six possible control edges (entry has no incoming edge), zero/one/two writes per block, read-before and read-after observation points. All 64 graph configurations and 64 write inventories are checked. Explicit path-state exploration closes cycles at the finite state fixed point and is independent of the GEN/KILL union algorithm. Five weakened algorithms must have counterexamples. No path-condition feasibility, aliasing, effects, exceptional edges, concurrency, or full SSA compiler proof is claimed. This is a separate reference from the structural SSA verifier #59; it does not authorize test exclusion, cache reuse, or merge qualification.

Observed reference result: `{"worlds":4096,"states":12784,"observations":49152,"maxIterations":4,"witnesses":{"omit-kill":3744,"single-sweep":2060,"include-unreachable":3776,"drop-join-predecessors":2004,"post-write-read":3744},"examples":{"include-unreachable":{"edges":[[],[],[]],"ops":[[],[],[]]},"omit-kill":{"edges":[[],[],[]],"ops":[["x"],[],[]]},"post-write-read":{"edges":[[],[],[]],"ops":[["x"],[],[]]},"single-sweep":{"edges":[[1],[1],[]],"ops":[[],["x"],[]]},"drop-join-predecessors":{"edges":[[1],[1],[]],"ops":[[],["x"],[]]}}}`.

## Ordered writes extension

A second bounded audit distinguishes each write occurrence by block and ordinal. It checks every point before, between and after up to two writes (including repeated writes to one binding) across all 64 graph configurations and seven ordered write sequences per block. The independent concrete oracle enumerates event-level states; the abstract solver uses block GEN/KILL summaries then reconstructs per-event definitions. Mutations collapse site identity, choose the first instead of last write in a block, or replace earlier observations with the post-block state. This remains a scalar MAY reference, not producer execution or proof of feasible paths.

V8 execution of the exact proposed module body: `{"orderedWorlds":21952,"orderedStates":151536,"orderedObservations":319872,"maxIterations":4,"witnesses":{"collapse-site":21024,"first-write-wins":8484,"post-block-read":21024}}`.

## Metamorphic checks and CI

Block renaming and edge-addition monotonicity are independent checks of the MAY relation. Exact model blob `1a10493aadd247ae5848ae3faef3da0cb9ef15bf` executed in V8 with result `{"renameChecks":4096,"edgeChecks":12288}`. The dedicated pull-request workflow runs the model on the exact checked-out head, with a read-only token and no persisted credentials. A successful reference audit does not qualify Rust, native compilers, generated guests, or all paths.
