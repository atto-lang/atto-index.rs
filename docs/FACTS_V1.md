# atto-index-facts-v1 (normative)

`attoc --index OUT.jsonl [--index-unit LOGICAL/PATH.atto] [--compiler-git-sha SHA]` writes one JSONL file per **unit** (source file). Line 1 is the `unit` header. Every other line is one record. A consumer MUST reject the whole unit when it finds:
- an unknown `schema`;
- an unknown record `kind`;
- a missing required field;
- a record whose `fn` is not declared earlier in the file.

Producers emit facts the compiler itself resolved, while checking. Text scanning is not an acceptable source of facts.

Callable `ret` and binding `type` must be explicit nonblank strings; callable `suspends` and binding `mutable` must be explicit JSON booleans. This also applies to partial and rejected records that are emitted. Unknown information must not become a consumer-invented empty type or `false` flag. Producers unable to supply these facts must not emit the affected declaration/binding as a v1 record. Validation applies at JSONL read and publication of in-memory units. This checks representation, not the correctness or authenticity of a compiler's inference.

## Keys

Keys are **unit-local**. The consumer qualifies them as `<unit>::<key>`. `builtin:` keys are global. A call into another file is the one exception: see [Calls into other files](#calls-into-other-files).

| Entity | Key | Stability |
| --- | --- | --- |
| function | `qname/arity` (`process/1`, `Counter.receive/1`) | stable under whitespace and reordering |
| binding | `<fn>#<name>@<n>`, the n-th declaration of `name` in that function, in source order | exact under shadowing |
| guard | `<fn>/g<i>` | stable within one compile |
| return port | `<fn>#return` | |
| parameter port | `<fn>#param<i>` (argument index, receiver excluded) | |
| state field | `field:<Owner>.<field>` | |
| constant of a file | `field:<name>`, or `field:<module>.<name>` in a module | |
| actor | `actor:<Name>` | |
| builtin | `builtin:<name>` | global |

## Records

| kind | fields |
| --- | --- |
| `unit` | `schema`, `unit`, `source_sha256`, `compiler`, `compiler_version`, `compiler_git_sha`, `outcome` (`accepted`\|`rejected`), `diagnostic`, `precision` (`start-pos`), `lines`, optional `dependencies[{unit, sha256}]` |
| `function` | `id`, `qname`, `arity`, `owner` (`top`\|`class:N`\|`actor:N`), `ret`, `suspends`, `line`, `col`, `end_line`, `coverage` (`full`\|`partial`), `gaps[]`, `rejected` |
| `binding` | `id`, `fn`, `name`, `type`, `mutable`, `role` (`param`\|`self`\|`local`\|`mail`), `param_index`, `line`, `col` |
| `ref` | `binding`, `fn`, `access` (`read`\|`write`), `line`, `col`, `guard` |
| `field_ref` | `field`, `fn`, `access`, `line`, `col`, `guard` |
| `call` | `fn`, `callee`, `call_kind` (`call`\|`builtin`\|`spawn`\|`send`\|`value`), `certainty` (`EXACT`\|`MAY`\|`UNKNOWN`), `line`, `col`, `guard`, `args[{reads[], direct}]` |
| `flow` | `fn`, `dst`, `src`, `rel`, `line`, `col`, `guard` |
| `guard` | `id`, `fn`, `parent`, `form` (`if`\|`elif`\|`else`\|`while`\|`for`\|`for-in`\|`match`), `arm`, `line`, `col`, `text`, `reads[]`, `negates[]` |
| `site` | `fn`, `line`, `col`, `guard` (one per checked statement) |

### Functions as values
A `call` record with the kind `value` says that `fn` names the function `callee`
without calling it there, as in `apply(twice, 3)`. Its `certainty` is `MAY` and its
`args` are empty: whoever gets the value can call it, with arguments that are not
known. So the function is among the references and callers of `twice`, and the
effects of `fn` are incomplete.

### Constants
A constant that a file declares is a field without an owner. Its uses are
`field_ref` records and `flow` records, as those of any field. What its own value
is made of is in no function, so it has no record. A constant of another file is
a gap of the function that reads it.

### Flow relations

| rel | meaning |
| --- | --- |
| `COPIED_FROM` | `dst` is a copy of `src` (scalar `x = y`, `copy!`) |
| `MOVED_FROM` | ownership moved (`take!`, an owned aggregate `x = y`) |
| `BORROWED_FROM` | `dst` is a loan of `src` |
| `DERIVED_FROM` | `dst` is computed from `src`; equality is unknown |
| `RETURNED_FROM` | `dst` receives the callee's `#return` |
| `PASSED_AS` / `PASSED_DERIVED` | an argument (exactly a binding / a computed value) flows into `callee#paramN` |
| `SENT_AS` | an actor message payload flows into the receiver's `#param0` (asynchronous) |
| `BINDS_PARAM` | added by the consumer: `fn#paramN` → that parameter's binding |

`guard.negates` lists the earlier sibling conditions that must be false for this arm to be reached. A record's `guard` is the innermost guard dominating it. `null` means no enclosing guard was recorded; it does not establish reachability.

## Coverage

A function whose body contains constructs the exporter does not model lists them in `gaps` and has `coverage: "partial"`. A rejected body is always partial. An absent edge in a partial function is **not** evidence of absence.

## Positions

Positions are 1-based lines and Unicode-scalar columns (the compiler's `Pos`). The current producer has start positions only (`precision: "start-pos"`). `end_line` is derived from the last statement site.

### Optional compiler-issued site key (v1 additive)
A site may carry an explicit local `id` of form `<fn>/site/<ordinal>`,
where ordinal is canonical unsigned decimal, assigned by the checked-body
site enumeration. The store qualifies it as `<unit>::<id>`. Legacy sites
without IDs remain unbound; duplicate or foreign-function site keys reject
the unit. The identifier is position-independent within the same checked
body traversal but edits can change enumeration; exact manifest/map binding
is still mandatory. This is a region candidate, not a claim that branch,
error or cleanup obligations are complete or that any probe executed.
Other compiler producers must implement equivalent checked site enumeration
and versioned identity; cross-backend identity parity is not established.
Reopen a legacy store with the writer to install the additive site_keys table,
then reingest compiler facts carrying IDs.

### Java producer positions
Java #2139 emits position-free facts (`precision: none`); unknown positions must not be treated as source locations.

### Calls into other files
A unit describes one source file, including one that imports others. Its header lists every other file the compiler read, directly or through another import, as `dependencies`:

```json
{"kind":"unit","unit":"src/main.atto","dependencies":[{"unit":"src/math.atto","sha256":"…"},{"unit":"src/gone.atto","sha256":null}]}
```

`sha256` is the hash of the content the compiler read, or `null` when it could not read the file. A rejected unit lists its dependencies too, because fixing an imported file can make it acceptable.

`callee`, and `src` or `dst` of a `flow`, may then name a function of a dependency by that file's own key: `src/math.atto::square/1`, `src/math.atto::square/1#param0`. Every other field stays unit-local, so a unit can call into another file but never declare or change anything there. The whole unit is refused when a `::` key names a file that is not in `dependencies` or has a `null` hash, or when a dependency is repeated, is the unit itself, or is not a valid unit path. Functions of modules are named as written (`text.twice/1` for `twice` in `module text`).

`update` checks a unit again when a file in its list was edited, added or removed. It refuses to publish when the compiler read different content from what the refresh hashed. `null` hashes are stored as the content found in the workspace, if any. A dependency outside the scanned workspace has nothing to compare with, so its importers are checked on every refresh. A header with no `dependencies` is a closed unit and keeps the receipt it always had.

`pr` reports still compile each file on its own, so a file with imports is reported as rejected there.

Same-name/arity overloaded Rust functions receive a build-scoped `~<resolved-index>` suffix. Duplicate function identities are rejected before writes. Ambiguous name-only call resolution is UNKNOWN, never EXACT. Stable cross-backend overload identity remains open.

### Source-bound parity profile
`atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto` additionally verifies actual source bytes, distinct named producers, nonempty producer versions, accepted outcomes, nonempty full-function inventories without gaps/rejections, and equality of the canonical position-free multisets. Matching empty/rejected/partial/same-producer streams remain diagnostic only. Producer metadata is self-reported, not authenticated. This is not cross-backend release qualification or a proof of producer completeness; require independently executed exact compiler/tree receipts and guest tests. Input budgets: 64 MiB per fact stream and 16 MiB source.

### Experimental SSA proof boundary (reference model only)
The executable `formal/ssa_dominance_model.mjs` explores a future separate
checked CFG/SSA evidence profile. It is not a change to the facts-v1 reader
or a claim that producers already export SSA. The bounded graph uses dense
block IDs, one entry, no incoming entry edges, explicit successors and no
unreachable blocks. Definitions have unique IDs; phi definitions precede
ordinary operations. An ordinary use requires an earlier same-block
definition or a dominating definition block. A phi requires exactly one
input per predecessor, available at the end of that predecessor, rather
than at the phi's destination. Backedges are allowed.

The reference verifier compares fixed-point dominators with an independent
path-avoidance oracle on every graph of one through four blocks in this
domain, plus valid/invalid def-use and phi fixtures. This does not prove
compiler-generated CFG completeness, types, effects, ownership, exception
edges, correspondence to source, or runtime equivalence. Those must be
separately bound to the exact compiler artifact and source manifest.

### Experimental typed SSA evidence v1 (separate host validator)
`tools/ssa-evidence-v1.mjs` exports `verifySsaEvidence(text, expectedUnit,
expectedSourceSha256)`. This does not ingest into the facts-v1 SQLite store.
The caller must independently hash exact source bytes and select the logical
unit; producer labels are declarations, not attestations.

The document is compact JSON in exact JSON.stringify round-trip form, with
an optional final LF. Duplicate keys and alternate encodings are rejected.
Header fields are schema (= atto-ssa-evidence-v1), unit, source_sha256,
compiler, compiler_version, functions. Each function has id (= name/arity),
params (ordered {id,type}), result and blocks. Block indices are dense,
entry is zero. Each block has phis ({id,type,inputs:[{from,id}]}), ops and
term. Definition IDs are function-local portable ASCII identifiers. Params
dominate all uses. Phis are simultaneous definitions with an operand per
predecessor. Every operation has id, type, op, and either value (const),
args (ordinary operation), or callee and args (call). Types are int/bool;
integers are canonical decimal strings within signed i64. Terminators are
{op:jump,to}, {op:branch,cond,yes,no} or {op:return,value}. Terminators alone
define CFG edges. Entry predecessors, unreachable blocks, duplicate branch
targets, malformed phis, missing definitions, use before definition,
non-dominating definitions, incorrect operand/result types and unresolved
calls reject. Call operation IDs distinguish occurrences within a function;
callee signatures are resolved against the complete declared function list.

Budget: 1,048,576 UTF-16 code units of JSON, 128 functions and 128 total
blocks, 4,096 definitions and 16,384 operand uses per document; at most
1,024 parameters/ordinary operands per function/operation. This is a narrow
structural profile, not an executable guest format. No integer overflow or
exception semantics, actor effects, ownership, CFG completeness, compiler
artifact binding or translation correctness is asserted. The receipt
explicitly keeps producer_attested, semantic_equivalence_proved and
g8_certified false. The JS scalar exporter in atto-source.js #375 emits a
straight-line subset of this format. No backend release qualification.

The experimental `compareSsaEvidence(left,right,expectedUnit,expectedSourceSha256)`
first validates both inputs. It compares function IDs and signatures, normalizes
function-local definition names by parameter/block/definition order, sorts
function declarations by ID and phi inputs by predecessor. Block numbering,
operation order, types, operand order, constants, call targets and terminator
targets remain significant. Equal structures from distinct declared producer
labels constitute a structural candidate only, not semantic equivalence or
authenticated compiler parity. Optimized equivalent programs may differ.
The Cranelift pilot in the earlier #291 projects checked scalar expressions into this
format, including conditional branch/phi joins. Its actual native execution
and cross-producer qualification require separate exact-head receipts.

### Checked arithmetic and verified CFG block arguments
The typed SSA structural validator additionally admits checked_add,
checked_sub and checked_mul with two int operands and an int result.
These are distinct from add/sub/mul: the structural comparator must not
erase the producer's checked arithmetic opcode. This is still not an
overflow/exception translation proof. Explicit exceptional successors
require a future profile. The .NET producer previously authored on #449 maps verified block
parameter slots to predecessor-indexed phi inputs and maps entry Argument
definitions to formal parameters. Duplicate predecessor edges reject
rather than collapsing potentially different argument payloads. Native
.NET execution and source-to-artifact correspondence remain unqualified.

### Canonical compiler CFG interoperability
The primary producer format remains atto-index-scalar-cfg-v1 (the existing
--index-cfg-v1 command in LLVM and .NET). The independent secondary verifier
tools/scalar-cfg-ssa-bridge.mjs transposes the overlapping checked normal-flow
scalar CFG into the experimental phi representation and checks the function,
block, definition and operand-use inventories against the primary checker.
It requires one entry Argument definition per formal slot, no incoming
entry edges or parallel predecessor edges, and the narrow secondary unit,
opcode and resource budgets. A valid primary document can therefore be
outside the secondary profile. This is not a replacement wire format,
producer attestation, raw receipt parser or translation equivalence proof.
It consumes an already parsed document and independently supplied source
unit/digest; exact raw-byte pins belong to the existing receipt pipeline.

### Complete canonical scalar opcode overlap
The secondary verifier now admits all thirteen canonical binary opcode
signatures, including CheckedDivide, NotEqualI64/Bool, the remaining
integer order comparisons and XorBool. Equal/NotEqual share secondary
tokens only when the verified operand types retain their identity.
Checked arithmetic retains a checked token. These are structural/type
checks, not a proof of arithmetic overflow, division trap, exception or
native guest semantics. Secondary document/resource/entry restrictions
still apply. The finite type matrix tests all eight input/result type
assignments per binary opcode. The bounded SMT model in
formal/ssa_opcode_projection.smt2 checks typed token injectivity and
two mutation controls; it is not an implementation refinement proof.
