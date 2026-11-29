# Pinned four-revision PR impact (preview)

Run `atto-index pr analyze --repo DIR --base FULL_OID --head FULL_OID --attoc PATH --cache DIR [--resolution-commit FULL_OID]`. No fetch; inputs and executable are operator-selected in a trusted isolated clone. The old branch-only command retains its behavior. The new pinned lane rejects noncommit IDs, shallow or ambiguous history, wrong resolution parents and overrides of a clean automatic tree. A conflicted merge without a submitted resolution emits no candidate; a clean merge uses the exact tree written by Git. A submitted resolution must have exactly ordered parents base, head and is always marked for review. The tree is read as Git blobs; the cache is trusted, source and compiler headers checked, not an independent attestation. A result is never merge authorization.

When available, the candidate is compiled for declared facts and compared to ancestor, base and head. The conservative impact includes union of all four declared reverse call graphs, with changed-unit roots from ancestor->base, ancestor->head, base->candidate and head->candidate. Removed edges remain relevant. Incomplete units, unresolved calls and candidate compiler rejection remain explicit. This is only closed-unit declared-call reachability: no proof that the graph is complete, no test exclusion, no semantic correctness claim. Existing runtime evidence remains unverified without independent exact-map binding. Legacy MCP stays unchanged; no network or remote execution added.

Run `node proofs/pr-four-revision-impact-model.mjs` for the finite independent matrix oracle: 262,144 graph/seed states and 256 unit-state cases, 34,560 counterexamples each to previous-only/candidate-only graph traversal and 40,960 to omitting candidate-specific seeds. Reference model executed; not native Rust. Native raw-header/CLI-dispatch/graph tests authored but unexecuted. Zero guest dependencies.

## Candidate-to-coverage priority handoff

Native pinned analysis now includes candidate.static_receipt from the existing
AttoIndex ingestion and snapshot implementation (null for rejected or empty
candidate inventories). This incurs an additional in-memory SQLite index for
the candidate; existing serialized input limits do not cap total heap usage.

Use the reference handoff with a trusted isolated Git object store:

    python3 tools/pr_priority_request.py --root DIR --repository OWNER/REPO --pr N --base BASE_OID --head HEAD_OID --analysis analysis.json --expected expected.json > handoff.json

For a submitted conflict resolution, add --resolution-commit FULL_OID. The
independently sourced expected object contains snapshot_id (Git snapshot),
static_snapshot_id, static_manifest_sha256, coverage_map_id, compiler_sha256
(native analyzer executable digest), expected_tests (complete test inventory).
Do not construct expectations solely by copying the observed analysis. The
reference recomputes Git snapshot identity, source inventory hashes and the
v1 static snapshot fingerprint; requires exact analysis ancestry/tree,
resolution identity and candidate inclusion; and preserves affected functions
absent from the candidate, including removals. Inputs are trusted reports,
not authenticated attestations. An arbitrary report can lie about its edges.
The request digest uses the Python canonical ASCII JSON reference format.

Extract .request from handoff.json and pass it to AttoIndex #29's
pr affected-sites STATIC_DB RUNTIME_DB REQUEST_JSON (requires a separately
prepared candidate static database and exact map for the candidate tree).
That API rechecks static receipt/map/manifest and emits .priority_request
for AttoCoverage #18. This is a scoped prioritization path; no test can be
omitted, and no current execution, G8 proof or merge authorization follows.
The bridge does not yet cover historical maps of different source trees or
automatically build the persistent candidate DB. Oversized function or test
inventories fail closed rather than truncate.

Reference tests: 5/5 in ordinary and optimized Python, including all 2,048
subsets of 11 identity mutations, actual local Git objects, invalid inventories,
unresolved and submitted resolution cases, duplicate/nonfinite JSON. Tested
blobs 6fca1883464ab89337be1b07aec97729f8dbfce8 and
93de972af3e8a4de6d58f514af77c8578b3a1c67. Native Rust receipt regression
authored, not executed; full native integration with #29 remains pending.

## Persistent candidate static index

Add `--candidate-db NEW_FILE` to pinned analysis. The operator-selected
destination parent must already exist and be trusted, with no hostile
concurrent mutation. The filename and canonical path must be UTF-8. An
existing destination or SQLite journal/WAL/SHM sidecar is refused. The
candidate database is built in a fresh same-filesystem staging directory
(mode 0700 on Unix; database mode 0600). The same native fact ingestion
and snapshot code is used; source bytes are stored for snippets. After
switching to DELETE journal mode, integrity checking, closing, and
read-only reopening to compare the receipt, the sealed database is
synchronized and hard-linked into the absent destination only after
analysis succeeds. A competing destination entry cannot be overwritten.
Rejected, unresolved or empty candidates cannot publish. The successful
report carries candidate.static_database and candidate.static_receipt.
Default no-output preview remains unchanged.

This is process-level no-clobber publication, not power-loss durability,
a hostile-directory sandbox, or transactionally coupled report delivery.
A crash after linking but before stdout can leave a valid DB without the
report; reanalyze into a new path and recheck identity. Requires hard-link
support; a failure does not fall back to overwriting. Linked dependency
manifests (#31/#34/#36) need separate integration after branch reconciliation;
no completeness or execution claims.

Executed local reference: 128 real SQLite/filesystem gate states, exactly
one publication and two no-clobber checks, in both normal and optimized
Python. Model blob 1d3074c6c25c1086f2a8117c3eb94a6be1057668. Z3 solved
formal/candidate_publication.smt2 (blob ad8ce01c4e20c558088135850a3ee769fc578015):
four UNSAT counterexample queries and two SAT nonvacuity witnesses under
the atomic hard-link assumptions. These are abstract/synthetic reference
checks, not verification of native Rust implementation. Native regressions
authored; compiler unavailable locally.
