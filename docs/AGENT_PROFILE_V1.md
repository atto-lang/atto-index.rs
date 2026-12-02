# Atto Agent Profile v1 integration

The normative owner is [atto-spec#456](https://github.com/atto-lang/atto-spec/pull/456). The local [registry](../schema/agent-profile-v1.json) is the exact content of [the proposed spec contract at 03e516b78ffd37be957604fb74b1821e914e243e](https://github.com/atto-lang/atto-spec/blob/03e516b78ffd37be957604fb74b1821e914e243e/contracts/agent-profile-v1.json), Git blob `dec788e64dc9d439a981fe08597daa3a71cddb6f`. Update the pinned commit/blob together with the vendored bytes after upstream changes; do not silently fetch or follow mutable branch contents.

The catalog includes all ten true switches, their enforcing authorities, required behavior, and existing typed AttoIndex discovery tools. The tool list provides guidance, not proof. The command and MCP endpoint have no arguments, do not mutate source or read arbitrary paths, and return identical JSON with `compliance: NOT_VERIFIED`. A standalone CLI query needs no SQLite database. MCP retains its existing operator opt-in refresh policy. No new runtime or guest dependency is introduced.

### Follow-up integration (not implemented here)

- Strict TOML manifest admission and compiler/formatter capability negotiation; explicit unknown for unsupported rules/backends.
- Snapshot-bound producer diagnostics and canonical import/name/overload metadata with stable resolved identity. Do not synthesize semantic aliases from source text or change existing arity/nominal enum overload semantics. Annotation and alias grammar remain separate spec work.
- Exact scope, compiler/config, source digest and snapshot-bound compliance reports; per-rule PASS requires independently validated evidence. Coverage alone is not an assertion receipt. Never treat partial facts, stale snapshots or zero-step CI as a pass.
- Read-only semantic edit plans, independently opt-in transactional application with expected source hashes, collision/visibility checks, compiler recheck and test evidence. No write access via the catalog tool.
- Backend-neutral conformance fixtures and exact-head guest tests for all supported targets.

Existing #84 consolidates AQL/fact parity/budget work; this slice does not alter its changed files or AQL grammar. Keep future evidence changes coordinated with #40, #59, #64 and #69 rather than creating parallel verification systems.
