# Scalar CFG structural fingerprints v1

The host-only API fingerprintScalarCfg(raw, source, expected) verifies
independently pinned raw receipt and source SHA-256 digests, exact unit
and producer identity, strict bounded integer-only JSON, and the existing
normal-flow scalar SSA checker. JSON duplicate members (including escaped
keys), malformed UTF-8, isolated surrogates, unsafe numeric IDs and
noncanonical numeric -0 reject. Raw receipt and source are bounded at
16 MiB each; JSON depth <=32 and value count <=500000.

    node formal/scalar_cfg_fingerprint_cli.mjs CFG.json SOURCE.atto LOGICAL_UNIT PRODUCER RECEIPT_SHA256 SOURCE_SHA256

The CLI reads bounded regular files (no final symlink on platforms
supporting O_NOFOLLOW), checks exact byte hashes and emits one report.
Pins must originate from a trusted independent build receipt; the helper
does not authenticate a compiler binary, configuration or source lowering.

Canonical form: sort functions by ASCII name, traverse each function
from entry using breadth-first discovery and ordered terminator edges
(true before false), assign block ranks in discovery order and SSA ranks
by block order, block parameter order and instruction order. Encode each
function as [name, return_type, parameter_types, blocks]; each block as
[parameter_types, instruction_rows, terminator_row]. Instruction rows
preserve type, opcode, canonical decimal i64/argument index, boolean,
ordered SSA operands, call target and ordered call arguments as applicable.
Terminator rows preserve return value or ordered target ranks and edge
arguments. Do not sort operations, branch arms, call arguments or operands.
Normalize decimal "-0" string to "0"; numeric IDs reject -0.

Hash JSON.stringify of the array
["atto-normal-flow-scalar-ssa-module-v1", unit, functions]
for the module; use
["atto-normal-flow-scalar-ssa-function-v1", unit, function]
for a function. Exact source and raw receipt identities are separate.
The module/function hashes are *structural projections*, not semantic
equivalence certificates. A function hash does not bind callee bodies;
the module hash binds the whole supplied module. Recorded direct call
edges are a lower bound, not a complete dependency manifest.

No claim of source-to-IR fidelity, exceptional control flow, ownership,
toolchain attestation, native lowering, termination, guest execution,
analysis reuse or test exclusion. All eligibility/completeness flags are
false. Equal structural projections across producers do not certify
backend parity; structurally different but semantically equivalent
graphs may produce different digests.

## Executed local evidence

Node 22, exact checker blob fedc5b353aa4a87accb00ac8005d1cc2fda1981b.
Implementation blob 6c11b302156ff2e8bfdd12953b20c13e0300f5e7.
Test blob 54930aaf71d00005767e70eb4603ddf9706e75a0:
5760 renaming/order cases, 7 valid structural mutations detected,
13 negative receipt/graph cases rejected.
Independent rooted ordered three-block graph model
3bfced4e746f1c2954ac004fc351cffa21034e65:
2197 graphs (962 reachable, 1235 rejected as unreachable),
5772 reachable graph relabeling checks, 481 rooted isomorphism classes,
no observed digest disagreement or collision in this finite domain.
CLI blob ad51c8d6bc18c7d07bfdce282539de8590f1b6f3 and test
a3a77730f34386896e52431c11bc4a200dc34724: one positive and six negative
actual child process cases passed on Linux.
SMT blob 87ae0ec54b85e35bff416b4919c9c6ef4204f415, actual libz3:
UNSAT UNSAT SAT UNSAT SAT SAT. Abstract bijective rank and literal
material model, not a proof of SHA-256 injectivity or JS refinement.

The .NET producer #452 has been merged independently, but no fresh
actual producer-to-fingerprint execution was available locally. Other
compiler CFG producers and exact-head native qualification remain pending.

## Transitive implementation projections (SCC condensation)

The optional host-only CLI mode is:

    node formal/scalar_cfg_fingerprint_cli.mjs --transitive CFG.json SOURCE.atto LOGICAL_UNIT PRODUCER RECEIPT_SHA256 SOURCE_SHA256

The API transitiveScalarCfg revalidates the raw CFG and exact pins through
fingerprintScalarCfg before computing any graph evidence. At most 65 functions
are admitted. Per-root iterative BFS computes reachability; mutual reachability
partitions strongly connected components (SCCs). In canonical function order,
hash each component callee-first using JSON.stringify of
["atto-scalar-cfg-scc-v1", unit, sorted [member, local_digest] pairs,
ordered internal [caller,callee] edges, ordered external
[caller,callee,callee_component_digest] edges]. Each function's transitive
projection hashes ["atto-scalar-cfg-transitive-function-v1",unit,name,
component_digest]. The module projection hashes
["atto-scalar-cfg-transitive-module-v1",unit,sorted [name,transitive_digest]
pairs]. Recursive SCCs are grouped; no recursive hash fixed point or
unbounded graph recursion. Function identities are retained even inside one SCC.
All dependency evidence is restricted to the admitted supplied module.

Exact local Node 22 evidence: helper df7c21a51972028774e8ea9f5e61fb5dbde8ae59,
oracle 0390343dca2cbfecdc3e5df332dc1953bc5e2086. All 512 directed
three-function graphs, 4608 SCC membership comparisons, 512 declaration
order checks, 4608 literal mutation/caller comparisons and 13824
single-edge-toggle/caller comparisons passed against independent
Floyd-Warshall reachability. Existing fingerprint/graph tests reran unchanged.
CLI helper 3418c99cb23771dc5f6c3701332fadea4be5ab65 and test
b406251b922a1a6a2b95158cd92c28940c38e391: 2 positive, 12 negative
actual child-process tests. Z3 model 14774fb05f2a723b57c2aebeaf6afd154d19797f
executed with libz3: UNSAT UNSAT UNSAT UNSAT SAT SAT, covering bounded
SCC equivalence, reachability, condensation cycles and edge mutation.
The finite graph evidence does not prove SHA-256 injectivity, the general
JS implementation, compiler lowering, semantic equivalence, or completeness.
No cache reuse, test exclusion, native/AOT qualification, or merge is authorized.
