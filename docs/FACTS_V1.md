# atto-index-facts-v1 (normative)

`attoc --index OUT.jsonl [--index-unit LOGICAL/PATH.atto] [--compiler-git-sha SHA]` writes one JSONL file per **unit** (source file). Line 1 is the `unit` header. Every other line is one record. A consumer MUST reject the whole unit when it finds:
- an unknown `schema`;
- an unknown record `kind`;
- a missing required field;
- a record whose `fn` is not declared earlier in the file.

Producers emit facts the compiler itself resolved, while checking. Text scanning is not an acceptable source of facts.

Callable `ret` and binding `type` must be explicit nonblank strings; callable `suspends` and binding `mutable` must be explicit JSON booleans. This also applies to partial and rejected records that are emitted. Unknown information must not become a consumer-invented empty type or `false` flag. Producers unable to supply these facts must not emit the affected declaration/binding as a v1 record. Validation applies at JSONL read and publication of in-memory units. This checks representation, not the correctness or authenticity of a compiler's inference.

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
`atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto` additionally verifies actual source bytes, distinct named producers, nonempty producer versions, accepted outcomes, nonempty full-function inventories without gaps/rejections, and equality of the canonical position-free multisets. Matching empty/rejected/partial/same-producer streams remain diagnostic only. Producer metadata is self-reported, not authenticated. This is not cross-backend release qualification or a proof of producer completeness; require independently executed exact compiler/tree receipts and guest tests. Input budgets: 64 MiB per fact stream and 16 MiB source.
