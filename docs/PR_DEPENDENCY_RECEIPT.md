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
