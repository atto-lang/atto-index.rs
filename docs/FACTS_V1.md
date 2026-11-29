# atto-index-facts-v1 (normative)

`attoc --index OUT.jsonl [--index-unit LOGICAL/PATH.atto] [--compiler-git-sha SHA]` writes one JSONL file per **unit** (source file). Line 1 is the `unit` header. Every other line is one record. A consumer MUST reject the whole unit when it finds:
- an unknown `schema`;
- an unknown record `kind`;
- a missing required field;
- a record whose `fn` is not declared earlier in the file.

Producers emit facts the compiler itself resolved, while checking. Text scanning is not an acceptable source of facts.

## Keys

Keys are **unit-local**. The consumer qualifies them as `<unit>::<key>`. `builtin:` keys are global.

| Entity | Key | Stability |
| --- | --- | --- |
| function | `qname/arity` (`process/1`, `Counter.receive/1`) | stable under whitespace and reordering |
| binding | `<fn>#<name>@<n>`, the n-th declaration of `name` in that function, in source order | exact under shadowing |
| guard | `<fn>/g<i>` | stable within one compile |
| return port | `<fn>#return` | |
| parameter port | `<fn>#param<i>` (argument index, receiver excluded) | |
| state field | `field:<Owner>.<field>` | |
| actor | `actor:<Name>` | |
| builtin | `builtin:<name>` | global |

## Records

| kind | fields |
| --- | --- |
| `unit` | `schema`, `unit`, `source_sha256`, `compiler`, `compiler_version`, `compiler_git_sha`, `outcome` (`accepted`\|`rejected`), `diagnostic`, `precision` (`start-pos`), `lines` |
| `function` | `id`, `qname`, `arity`, `owner` (`top`\|`class:N`\|`actor:N`), `ret`, `suspends`, `line`, `col`, `end_line`, `coverage` (`full`\|`partial`), `gaps[]`, `rejected` |
| `binding` | `id`, `fn`, `name`, `type`, `mutable`, `role` (`param`\|`self`\|`local`\|`mail`), `param_index`, `line`, `col` |
| `ref` | `binding`, `fn`, `access` (`read`\|`write`), `line`, `col`, `guard` |
| `field_ref` | `field`, `fn`, `access`, `line`, `col`, `guard` |
| `call` | `fn`, `callee`, `call_kind` (`call`\|`builtin`\|`spawn`\|`send`), `certainty` (`EXACT`\|`MAY`\|`UNKNOWN`), `line`, `col`, `guard`, `args[{reads[], direct}]` |
| `flow` | `fn`, `dst`, `src`, `rel`, `line`, `col`, `guard` |
| `guard` | `id`, `fn`, `parent`, `form` (`if`\|`elif`\|`else`\|`while`\|`for`\|`for-in`\|`match`), `arm`, `line`, `col`, `text`, `reads[]`, `negates[]` |
| `site` | `fn`, `line`, `col`, `guard` (one per checked statement) |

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

The current closed-unit ingestion profile rejects the reserved `::` separator in emitted local identities and references. Linked qualified keys require a future dependency-manifest admission path. Builtin keys remain global. Producers using namespace names must encode them without the reserved separator until the shared key encoding is specified.

Same-name/arity overloaded Rust functions receive a build-scoped `~<resolved-index>` suffix. Duplicate function identities are rejected before writes. Ambiguous name-only call resolution is UNKNOWN, never EXACT. Stable cross-backend overload identity remains open.

### Source-bound parity profile
`atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto` additionally verifies actual source bytes, distinct canonical declared producers (`atto-source.` followed by a nonempty lowercase ASCII letter/digit/hyphen suffix, shared with the declaration projection), nonempty producer versions, accepted outcomes, nonempty full-function inventories without gaps/rejections, and equality of the canonical position-free multisets. Matching empty/rejected/partial/same-producer streams remain diagnostic only. Full-profile admission additionally checks required typed fields on every record, including nullable fields, nested call arguments and duplicate binding/guard keys. Missing fields on both sides do not establish full-profile parity. The legacy diagnostic parser and comparison remain separate; shape validation cannot prove semantic completeness. Producer metadata is self-reported, not authenticated. This is not cross-backend release qualification or a proof of producer completeness; require independently executed exact compiler/tree receipts and guest tests. Input budgets: 64 MiB per fact stream and 16 MiB source.

### Declaration and top-level parameter inventory admission
The closed scalar declaration comparison is a restricted pilot, not the general
AttoLang identifier grammar. Function and parameter names in this projection
must be ASCII identifiers of 1–128 bytes; the parameter arity is at most 1024.
Every explicit parameter index must occur exactly once in the range
0..arity, with unique names and canonical keys. Local bindings may appear in
fuller producers but must not carry parameter indices. Non-scalar roles are
not admitted by this restricted projection.

Full position-free parity additionally verifies function-local references,
acyclic guard dependencies and dense explicit parameter inventories for
top-level callables. Diagnostic equality may still hold for malformed streams,
but such a match cannot be a parity candidate. Actor/class receiver conventions
are outside this top-level inventory check; neither profile attests producer
execution or establishes semantic completeness.

### Closed scalar call and flow endpoint consistency
For full-profile admission on closed top-level int/bool/void callables with
scalar bindings and no field references, exact calls must resolve to declared
callables with matching arity or use a nonempty builtin key. Direct arguments
must have exactly one lexical read; repeated argument reads are rejected.
Local copy/derivation edges require a local binding source and local binding
or return destination. Passed-argument and returned-value edges must have a
recorded call witness in the same function and guard context, including the
argument index, source binding and direct/computed classification where
applicable. Other owner/type profiles require separate endpoint rules.
Argument flow counts must conserve the multiset of declared call argument
reads, including repeated calls with identical caller/guard/port keys.
Return-flow checks still establish witness existence only. This does not
establish per-occurrence identity, SSA definitions or dynamic reachability.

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
The Cranelift pilot in #291 projects checked scalar expressions into this
format, including conditional branch/phi joins. Its actual native execution
and cross-producer qualification require separate exact-head receipts.

### Checked arithmetic and verified CFG block arguments
The typed SSA structural validator additionally admits checked_add,
checked_sub and checked_mul with two int operands and an int result.
These are distinct from add/sub/mul: the structural comparator must not
erase the producer's checked arithmetic opcode. This is still not an
overflow/exception translation proof. Explicit exceptional successors
require a future profile. The .NET #449 producer maps verified block
parameter slots to predecessor-indexed phi inputs and maps entry Argument
definitions to formal parameters. Duplicate predecessor edges reject
rather than collapsing potentially different argument payloads. Native
.NET execution and source-to-artifact correspondence remain unqualified.
