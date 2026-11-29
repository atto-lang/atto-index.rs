# PR dependency receipt verification (closed-unit preview)

After a candidate database has a compiler-issued dependency manifest published by
the combined fact/manifest API, independently pin its five SHA-256 identities and run:

    atto-index pr dependency-receipt DB STATIC_ID STATIC_MANIFEST CONFIG FACTS DEP_MANIFEST

The static ID and static manifest use the existing PR snapshot contract. CONFIG
and FACTS use the dependency store configuration and fact inventory digests.
DEP_MANIFEST is SHA-256 of UTF-8 compact JSON of
["atto-pr-dependency-manifest-v1", rows], where each row is
[id, interface, implementation, analysis, edges]. Rows are ordered by
declaration ID; edges are [target, dimension, consumed] ordered by target,
dimension (interface, implementation, analysis), then consumed digest.
All strings are serialized without Unicode normalization.

The command reads both sets of receipts inside the same SQLite snapshot,
revalidates generation, configuration, fact inventory, declaration inventory,
dependency consumption and the known exact direct-call lower bound. A missing
or stale manifest fails. Expected identities must be independently pinned,
not copied from this command's observed state. The result never authorizes
test exclusion or a merge. It does not verify Git tree membership, compiler
authenticity, linked package completeness, runtime coverage, or actual tests.

The candidate DB producer (#33) does not yet emit a compiler-issued dependency
manifest; no synthetic manifest is generated to satisfy this API. Integration
with its staged publication awaits compiler-side support and branch
reconciliation. The current API is intentionally a read-only verification
boundary, not a combined candidate publisher.

Reference model: 1,024 mutations of synthetic SQLite receipt states and 3 WAL
snapshot checks in both normal and optimized Python. Exact executed blob
8ef88202a1137b357bbaa9d52b1f7138de2c108a. Native regression tests are authored;
native compiler build and execution remain pending.

## Compiler-issued direct-call evidence (not a complete manifest)

Rust producer PR #903, stacked on its closed-unit admission PR #896,
adds an opt-in check-only mode:

    attoc --check SOURCE.atto --index NEW_BUNDLE.json --index-unit src/main.atto --index-dependency-evidence

The output is one JSON object, schema atto-index-dependency-evidence-v1,
with exact facts_jsonl bytes, facts_sha256, source_sha256, logical unit,
sorted unique declaration IDs and sorted unique [owner,target] direct calls.
The producer derives edges from checker-resolved local function indexes,
not source text. It refuses unsupported scalar profiles, partial or rejected
records, unresolved calls, nonlocal targets and ambiguous declarations.
Existing destinations are not overwritten. A failed file write can leave a
partial file; the consumer checks the whole-bundle digest and strict framing.

Independently verify with a trusted build receipt supplying the bundle digest:

    python3 tools/dependency_evidence.py --bundle NEW_BUNDLE.json --source SOURCE.atto --bundle-sha256 PINNED_SHA256 --unit src/main.atto --compiler atto-source.rs --version VERSION

The validator checks the declared producer/version, exact source bytes,
embedded fact hash and exact graph projection of the admitted recorded rows.
It rejects duplicate JSON keys, nonfinite or fractional numbers, malformed
UTF-8, duplicate declarations, unknown endpoints, nonexact calls, and graph
omissions/additions. It is not the full native facts parser, nor an executable
or configuration attestation. No dependency dimension fingerprints are
invented, and manifest_eligible, dependency_complete, can_skip_tests and
merge_eligible remain false. A full compiler-issued three-dimension manifest
is still needed for combined publication. Other backends may implement this
wire format only when their declared graph actually satisfies the profile.

Local reference evidence: all 512 directed three-node graphs (including
self-edges), 511 single-edge omission mutations, 1,024 identity/profile
mutation subsets, and bad-pin/duplicate/number checks passed in both Python
modes. Exact blobs a32bb28c87e51602158a45c216205d2542c6fd5f and
300336b21e758c96206f136630672ab1f42230d4. Actual libz3 execution of
formal/dependency_lower_bound.smt2 (007840e1fc0cff8b0f734ba3659994e9831055af):
UNSAT UNSAT SAT SAT. The SAT counterexample shows why exact declared
projection is not actual dependency completeness. Native producer tests
authored, not executed.
