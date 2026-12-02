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

### Follow-up integration (not implemented here)

- Strict TOML manifest admission and compiler/formatter capability negotiation; explicit unknown for unsupported rules/backends.
- Snapshot-bound producer diagnostics and canonical import/name/overload metadata with stable resolved identity. Do not synthesize semantic aliases from source text or change existing arity/nominal enum overload semantics. Annotation and alias grammar remain separate spec work.
- Exact scope, compiler/config, source digest and snapshot-bound compliance reports; per-rule PASS requires independently validated evidence. Coverage alone is not an assertion receipt. Never treat partial facts, stale snapshots or zero-step CI as a pass.
- Read-only semantic edit plans, independently opt-in transactional application with expected source hashes, collision/visibility checks, compiler recheck and test evidence. No write access via the catalog tool.
- Backend-neutral conformance fixtures and exact-head guest tests for all supported targets.

Existing #84 consolidates AQL/fact parity/budget work; this slice does not alter its changed files or AQL grammar. Keep future evidence changes coordinated with #40, #59, #64 and #69 rather than creating parallel verification systems.
