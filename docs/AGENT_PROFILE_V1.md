# Atto Agent Profile v1 integration

The normative owner is [atto-spec#456](https://github.com/atto-lang/atto-spec/pull/456). The local [registry](../schema/agent-profile-v1.json) is the exact content of [the proposed spec contract at 03e516b78ffd37be957604fb74b1821e914e243e](https://github.com/atto-lang/atto-spec/blob/03e516b78ffd37be957604fb74b1821e914e243e/contracts/agent-profile-v1.json), Git blob `dec788e64dc9d439a981fe08597daa3a71cddb6f`. Update the pinned commit/blob together with the vendored bytes after upstream changes; do not silently fetch or follow mutable branch contents.

The catalog includes all ten true switches, their enforcing authorities, required behavior, and existing typed AttoIndex discovery tools. The tool list provides guidance, not proof. The command and MCP endpoint have no arguments, do not mutate source or read arbitrary paths, and return identical JSON with `compliance: NOT_VERIFIED`. A standalone CLI query needs no SQLite database. Both discovery tools bypass SQLite and auto-refresh, even on an auto-refresh-enabled server. Other semantic queries retain their existing operator opt-in refresh policy. No new runtime or guest dependency is introduced.

### Strict configuration adapter

`atto-index agent-validate ENTRIES_JSON` and `atto_index_agent_validate` (argument `entries`) accept an ordered JSON array of exactly ten `[key, boolean]` pairs representing the extracted TOML table. This representation intentionally preserves duplicate keys rather than silently using last-wins JSON object semantics. Reject unknown, duplicate, missing or non-boolean settings, malformed pairs, extra arguments and CLI input over 8 KiB. Return STRICT only when every setting is true, otherwise CUSTOM; both remain NOT_VERIFIED. This is not a TOML parser or workspace admission gate. A manifest adapter must parse full TOML using a conforming parser, preserve/reject duplicate assignments before handing settings to this adapter, and bind the exact source/config to compiler receipts. No core safety can be disabled.

Tests cover all 1,024 boolean assignments, malformed entries, CLI/MCP equality and discovery without a database or compiler even with auto-refresh enabled.

### Integrity and transport hardening

The exact catalog bytes must hash to SHA-256 `28eaedc6812426e603c4d56d79725db76003a91550cb25a8349a4951b36ea3ef` before any discovery or configuration response. The reported `catalog_sha256` identifies those bytes; this detects accidental drift, not a malicious build or independent signing. The settings digest is SHA-256 over compact JSON of the array `["atto-agent-settings-v1", catalog_sha256, sorted_pairs]`, where pairs are ordered by ASCII key. It binds extracted switch values and catalog revision, not the original TOML bytes, source tree or compiler execution. A matching digest alone never qualifies compliance.

MCP rejects duplicate JSON object keys at every depth (including escaped-equivalent keys) before dispatch, preserving the existing bounded transport and parser nesting limit. Unknown tools and non-object arguments are rejected before automatic refresh. The host uses the existing locked serde version as a direct dependency; no guest dependency or permissions change. A regression test sends raw duplicate-key messages and verifies the server remains live without creating a workspace.

### Evidence correlation

See [AGENT_EVIDENCE_V1.md](AGENT_EVIDENCE_V1.md) for the read-only declared snapshot, rule receipt and coverage assertion correlation API. It does not authenticate producers or qualify compliance.

### Structured diagnostics

See [AGENT_DIAGNOSTICS_V1.md](AGENT_DIAGNOSTICS_V1.md) for the independent rejected-source inspection lane and Rust/Wasm pilot producer. No profile rule mapping or authenticated execution is claimed.

### Return-clause semantic indexing (target, not emitted yet)

Coordinate [atto-spec#458](https://github.com/atto-lang/atto-spec/pull/458), [Rust compiler #895](https://github.com/atto-lang/atto-source.rs/pull/895), [Java compiler #1691](https://github.com/atto-lang/atto-source.java/pull/1691) and [conformance #845](https://github.com/atto-lang/atto-platform-conformance/pull/845). Do not infer types or callable identities by scanning tokens. A future compiler-owned fact extension should bind each return clause to the accepted source unit and compiler/config identity and expose:

| Field | Required invariant |
| --- | --- |
| owner_id, owner_kind | Stable resolved callable, lambda or value-dispatch-arm identity; never infer from a source spelling. |
| declared_type_id | Resolved type identity or explicit absent/infer marker. Not a guessed display string. |
| resolved_type_id | Concrete statically checked type; explicit unknown when unsupported. |
| spelling | Inferred, colon, fat-arrow, grouped-colon, grouped-fat, leading-angle, leading-group, legacy-block, postfix-ascription. Unrecognized/experimental forms remain unknown. |
| clause_span, body_span | Exact half-open UTF-8 byte spans into the digest-pinned source; boundary-aligned and within the correct file. An inferred annotation has no clause span. |
| return_destination | Resolved lexical callable or ARM_RESULT owner; a select payload is not its Future carrier. |
| effects, ownership | Existing checked fact IDs or explicit coverage gaps; annotation never manufactures capabilities. |

These are proposed data fields, not additions to the accepted facts-v1 schema. Introduce a versioned extension with producer negotiation and reject unknown, duplicated or cross-unit fact IDs. Equal resolved types do not establish equivalent evaluation, capture, cleanup or effects. Preserve the original annotation token range for editor tooling; do not normalize away the source spelling. A rewrite requires source snapshot CAS, exact owner and span binding, a compiler recheck of before/after semantic facts, unchanged effects/ownership/return destination, and independently executed positive and negative evidence. Unsupported facts and proposals must not grant semantic edit authority or profile PASS. A dry-run must have no workspace writes; no new mutation API is authorized here.

Acceptance witnesses: two alternate spellings with identical resolved scalar type but distinct source spans; an inferred result; nested grouped ascription distinct from a trailing whole-body clause; duplicate/malformed clauses with no accepted fact; mismatching annotation with no artifact; nested lambda versus outer arm return owner; Future payload versus carrier; Unicode byte-span boundary and stale-source rejection. Route the pilot through existing agent diagnostics/evidence APIs only after compatible compiler producers and independent receipts are available.

### Return-clause inspection pilot (read-only library, CLI and MCP)

`agent_profile::inspect_return_clauses_json` accepts a bounded strict JSON request
with `expected`, `source`, and `report`. Expected identity has exactly
`unit`, `source_sha256`, `compiler`, `compiler_git_sha`,
`config_sha256`, and `snapshot_sha256`; independently obtain these values
before inspection. The report has schema `atto-return-clause-facts-pilot-v1`,
the same identity, outcome `accepted`, and a facts array. It is not a
facts-v1 ingestion extension. Maximum request 512 KiB, source 64 KiB, facts 512.
Each row uses the fields described above plus `carrier_type_id` (nullable,
select arms only). The pilot supports callable, lambda, match_arm, switch_arm
and select_arm owner kinds; CALLABLE_RETURN and ARM_RESULT are declared
destination *kinds*, not verified lexical destination IDs. Type IDs are opaque,
resolved unknown is null, and effects/ownership must be UNKNOWN until index
joins exist. Spans are nonempty half-open byte offsets (`start`, `end`);
prefix clauses precede the body and postfix clauses follow it. Inferred rows
have null declared type and null clause span and are not valid for named callable owners. An explicit `: infer` or `-> infer` instead uses `named-infer-colon` or `named-infer-arrow`, a nonempty clause span, null declared type, and a required checked resolved type ID. Duplicate owner IDs and exact
duplicate clause spans reject. Prefix-angle and prefix-bullet are recognized
spelling labels, not grammar validation. `named-arrow` identifies a named callable's `-> T` result clause and is accepted only for callable owners.

The Rust compiler producer candidate [atto-source.rs #893](https://github.com/atto-lang/atto-source.rs/pull/893) adds a host-only `emit_return_clause_report` library entry point for the existing closed, checked scalar root-function subset. It captures original parser-consumed colon or named-arrow and braced-body positions, validates checked return types, and maps Unicode scalar columns to exact UTF-8 byte offsets. Explicit named infer is also captured, retaining its written clause span and checked int/bool return type, without fabricating a declared concrete type. Unsupported or missing provenance fails closed; no omitted named result, lambda, dispatch, generic, alias or non-braced facts are fabricated. Producer owner IDs exceeding the consumer's 512-byte bound reject. Build/config/snapshot identities remain caller-declared. The matching inspector fixture is authored, not a live producer-to-consumer execution receipt.

This validates the shape and source digest of declared facts only. It does
not prove clause token contents, span ownership, canonical types, carrier
relationships, completeness, actual snapshot freshness, producer authenticity,
or successful compilation. Empty facts cannot establish coverage. A future
producer/consumer protocol must bind real lexical destination and semantic
fact IDs and independently check before/after snapshots. The CLI `atto-index agent-return-clauses REQUEST_JSON` (or `atto-index agent-return-clauses -` with UTF-8 JSON on stdin) and MCP tool
`atto_index_agent_return_clauses` use the same inspector, before database access
or automatic refresh. MCP retains its existing 64 KiB total message limit;
CLI argument length is additionally constrained by the host OS. The 512 KiB
library request cap does not increase either transport limit. No database
ingestion, semantic edit application, or compliance PASS is enabled. The library response explicitly denies authority to edit, skip
tests, or qualify merges.

The Rust producer candidate exposes `attoc --return-clause-report SOURCE.atto UNIT COMPILER_SHA CONFIG_SHA256 SNAPSHOT_SHA256`, a check-only stdout JSON report. Combine that report with the unchanged source string and independently obtained expected identity for inspection. For larger reports, prefer stdin: it avoids OS argument-length limits and exposing source text in process arguments. The stdin path reads at most 512 KiB plus one detection byte, rejects malformed UTF-8 and strict JSON failures, and does not open a database or refresh a workspace. The declared compiler/config/snapshot IDs are not authenticated. The new CLI/MCP regression uses an authored producer-shaped fixture; a live cross-repository execution receipt is still required.

### Live compiler-to-index bridge test

The opt-in test in `tests/return_clause_live_bridge.rs` consumes a locally
provisioned native compiler binary, never a fabricated report or a cross-repo
checkout. Build and provision the compiler independently from the intended
source revision, verify its binary digest, and run from the index checkout:

```sh
ATTO_RETURN_TEST_ATTOC=/absolute/path/to/attoc \
ATTO_RETURN_TEST_COMPILER_SHA="$COMPILER_SHA" \
ATTO_RETURN_TEST_BINARY_SHA256="$COMPILER_BINARY_SHA256" \
cargo test --locked --test return_clause_live_bridge -- --ignored --nocapture
```

All three environment values are required; no missing-binary fallback is
allowed. The test checks the binary digest before and after execution, native
stdout determinism, exact UTF-8/CRLF source spans, explicit inference versus
concrete result IDs, and actual library/CLI/MCP output equivalence. It tests
stale source, cross-unit identities, rejection without a report, and absence
of automatic refresh or database creation. It is ignored by ordinary Cargo
test runs; a passing default test run is not live bridge evidence. Binary and
source revision association must be established independently; the digest is
not build attestation. No private export or implicit network access.

For the known Rust named-root producer, the consumer also checks int/bool
resolved type IDs, declared/resolved equality for concrete annotations, and
the expected marker/type/brace endpoints in the supplied source. This is not
a parser or proof of the spans' ownership. Successful inspection returns
`declared_identity` and `report_value_sha256` (SHA-256 of the compact
`serde_json::to_vec` representation of the parsed report value). This is a
binding to normalized JSON, not the original wire bytes or authenticated
semantic facts. It must not be used as a test exclusion or merge receipt.

The existing Rust exporter checks straight-line root functions directly
against checked IR. Lambda lowering does not currently preserve an indexed
source-to-checked-callable identity in this path; a lambda or dispatch report
must remain rejected until such provenance is available. Do not infer an
owner or resolved type from annotation text.

### Follow-up integration (not implemented here)

- Strict TOML manifest admission and compiler/formatter capability negotiation; explicit unknown for unsupported rules/backends.
- Snapshot-bound producer diagnostics and canonical import/name/overload metadata with stable resolved identity. Do not synthesize semantic aliases from source text or change existing arity/nominal enum overload semantics. Annotation and alias grammar remain separate spec work.
- Exact scope, compiler/config, source digest and snapshot-bound compliance reports; per-rule PASS requires independently validated evidence. Coverage alone is not an assertion receipt. Never treat partial facts, stale snapshots or zero-step CI as a pass.
- Read-only semantic edit plans, independently opt-in transactional application with expected source hashes, collision/visibility checks, compiler recheck and test evidence. No write access via the catalog tool.
- Backend-neutral conformance fixtures and exact-head guest tests for all supported targets.

Existing #84 consolidates AQL/fact parity/budget work; this slice does not alter its changed files or AQL grammar. Keep future evidence changes coordinated with #40, #59, #64 and #69 rather than creating parallel verification systems.
