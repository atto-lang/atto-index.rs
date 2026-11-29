# PR snapshot v1 (host reference; not a merge gate)

Run from a trusted, isolated local Git object database with Git >= 2.38 with merge-tree --no-messages -z support and Python 3:

    python3 tools/pr_snapshot.py --root /trusted/repo --repository atto-lang/atto-source.rs --pr 897 --base FULL_BASE_OID --head FULL_HEAD_OID

The caller must fetch live authenticated GitHub PR metadata and objects, verify repository identity, pin base/head and re-resolve before action. The reference never fetches or authenticates a PR, never authorizes merge, and never executes tests or compiles a guest. Git merge-tree writes objects but does not change HEAD or the worktree. Do not run against untrusted Git configuration, hooks, custom merge drivers, grafts or alternates; use an isolated controlled clone with no executable drivers. No automatic external source mirroring.

The canonical snapshot ID is SHA-256 of compact sorted-key ASCII JSON of snapshot only. Paths are sorted hex-encoded Git path bytes, not symbols. Base and head changes are ancestor-relative; candidate changes are base-relative. A conflicted tree is never a valid candidate. Reject shallow, unrelated or ambiguous merge-base histories rather than guess. A resolved candidate upload is a future operation. Git's NUL-delimited unmerged stage records are returned as conflict_stages with path_hex, stage (1 ancestor, 2 base, 3 head), mode and object_id. Missing stages represent absence; they must not be synthesized. This inventory is not a complete semantic conflict report. Its sorted digest is bound into snapshot identity; old draft snapshot IDs are invalidated. Git strategy/version/config and all compiler/dependency identities must be bound by the orchestrator before qualification.

Identity matching compares ten explicitly required fields, not receipt authenticity or reachability. Only exact equality yields IDENTITY_MATCH; malformed/missing fields yield UNKNOWN. A match never confers coverage, proof or merge readiness. Independently verify expected identity from the current snapshot, trusted compiler/artifact, test policy and exact map; never trust PR-authored JSON. Fresh static/runtime evidence needs separate provenance and independent compiler-produced manifests. Do not use historical runs as candidate coverage.

Next: native Rust shared protocol, GitHub resolver, compiler-specific adapters for Rust/Java/LLVM/Forge/JS/.NET/Cranelift, typed semantic differences and conflict stages, conservative reverse dependency/test selection, candidate execution and proof verification, read-only MCP and AQL query surface. Partial or unsupported producers return UNKNOWN; missing coverage is NOT_EXECUTED, never unreachable. No guest runtime changes (zero-GC/full AOT preserved). Cross-backend identity conformance does not imply compiler semantic parity.

Run reference tests: python3 -m unittest discover -s tools -p test_pr_snapshot.py -v. Bounded enumeration covers all 2^10 identity mutation subsets, not an unbounded proof or Rust/compiler execution.

Round 2 regression evidence: 10/10 Python tests executed on Git 2.47.3, including 16 stage subset/permutation cases, 5 malformed/contradictory record cases, exact stage OIDs, delete/modify and unusual path bytes. No Rust, compiler, or hosted execution claim.
