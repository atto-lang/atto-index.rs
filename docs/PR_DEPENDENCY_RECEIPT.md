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

## Portable declared scalar interface projection

`tools/interface_projection.py` separately verifies source-bound facts-v1
declaration rows, including partial-body producers. The caller pins exact
fact digest, logical unit, producer and version. Parameter inventory must
have unique names/keys and exactly the ordinals 0 through arity-1.
The per-function SHA-256 domain is compact UTF-8 JSON of
["atto-declared-scalar-interface-v1", unit, key, qname, arity, "top",
return_type, false, ordered_parameters], with each parameter represented
as [ordinal, name, type, mutable]. This deliberately omits producer and
positions to permit cross-producer declaration comparison; it does not
establish a complete interface/ABI or semantic fingerprint. Source and
fact hashes are retained separately. It does not authorize analysis reuse,
manifest admission, test omission or merge. It is not a full facts parser.

Run:
    python3 tools/interface_projection.py --facts FACTS.jsonl --source SOURCE.atto --unit LOGICAL --producer atto-source.rs --version VERSION --facts-sha256 PIN

The same exact helper is reused in #42's five-producer differential gate;
that gate compares against independently specified fixture declarations
and records per-producer digests, not external producer attestation.

Locally executed exact helper/test blobs 9b9051b852d8a199a2acb4fe902ae722e21374c2,
b8d04f2d4366c678ec12c24dadff2826d570568c, and 56a5299a16780ea27090fbe9b6cde60bfacf242a:
5/5 tests in each of normal and optimized Python; 96 distinct finite interface
states, 1,024 mutation subsets and 42 synthetic producer-label/permutation
cases in each mode. Historical bools source blob 21b6b2c8e23e2d999c891e9544f0c2b21de44b9b,
Rust fact blob f6d2b4100a6da12f1d1997d25201a1d2a3b3fe5d and Java fact blob
7a1c03eda821b03419564e18987fe03c56200d40 were independently SHA-verified
and replayed: two matching function signatures. No fresh compiler build.

Actual libz3 model formal/interface_projection.smt2 (blob
5343babdf56b82b3140db83fbee346d63b90838e) returned UNSAT SAT SAT SAT SAT:
equal abstract tuple material cannot differ in a modeled field; omitting
order can lose distinctions; body and configuration equality do not follow
from interface equality; a matching full state is possible. No SHA-256
injectivity or implementation refinement proof is claimed.
