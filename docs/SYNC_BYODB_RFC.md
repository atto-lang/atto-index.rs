# RFC: AttoIndex Sync v0 — bring your own database

Status: proposed; SQL schema prototype only, not a working sync release.

## Contract and setup

The local SQLite database remains authoritative for local queries and offline
operation (`.atto/index/static.sqlite`, or the user's `--db` override).
A remote is optional, owned and explicitly configured by the user. The client
connects directly to PostgreSQL using the user's connection URI. Neon is the
first hosted compatibility target, ordinary PostgreSQL the portable baseline.
No Atto account, mandatory gateway, hosted service, Neon API key, or runtime
dependency in generated Atto programs. A future optional gateway is a separate
adapter; it is not required for direct synchronization.

Proposed CLI (not yet implemented):
```sh
# Populate ATTO_INDEX_REMOTE_URL privately from your secret manager or shell.
atto-index remote add origin --url-env ATTO_INDEX_REMOTE_URL
atto-index remote init origin
atto-index sync --remote origin --push
atto-index sync --remote origin --pull
atto-index sync --remote origin
atto-index sync status --remote origin
atto-index sync --offline
```

The public `atto index` spelling requires the main dispatcher. Configuration
stores only a secret reference, explicit repository ID and opt-in policy;
never persist or print a password-bearing URI, pass it in process arguments,
commit it, or include it in telemetry, error messages or MCP responses.
Support PostgreSQL URI formats from users' providers; require certificate
and hostname verification for nonlocal connections, reject insecure TLS
settings, redact driver errors, and never silently downgrade TLS. Use an
explicit initialization/migration command and a distinct migration role.
Routine sync uses a narrowly privileged role. A URL alone does not imply
consent to upload all workspaces: require per-repository authorization.
No automated network activity before opt-in; no implicit remote fallback.
Use connection/statement deadlines and bounded backoff. Offline indexing
must continue after authentication failure, remote downtime or quota errors.

## Identity and portable payload

Existing SQLite rows are materialized query data, with local IDs, generation,
source snippets, and machine-bound refresh identity. Never replicate raw
SQLite/WAL files, mtime, absolute paths, row IDs, or raw refresh identity.
Keep a portable, validated JSONL bundle at ingestion/refresh time; do not
attempt lossless reverse reconstruction from derived rows. Existing databases
without retained bundles must reindex to become syncable. Default scope is
committed immutable Git trees only; explicit worktree synchronization is
future work. Source bytes are excluded by default; even semantic facts
(e.g. guard text, diagnostics, names, literal values) can reveal source.
Require informed opt-in for private data and classify rejected diagnostics
before export. Local snippets are rehydrated only from hash-verified source.

v0 uses complete closed source units, not arbitrary function fragments.
Define a versioned canonical encoding before enabling transfer: UTF-8, stable
object-key order, deterministic record ordering preserving multiplicity and
the facts-v1 function-before-use constraint, no floating-point ambiguity,
length-delimited domain separation for hashed identities. Input identity binds
repository ID, unit path, source SHA-256, compiler executable digest and
version, optional compiler Git SHA, target/profile, fact schema, analysis
version, and all consumed dependency fingerprints. Do not use local machine
paths or timestamps as cache keys. Preserve full backend provenance; do not
assume two compilers are interchangeable merely because their outputs agree.
Use a separate normalized comparison for backend parity. A matching hash
is integrity, not proof of compiler correctness or authenticated evidence.
Missing dependency/producer identity => not reusable. Linked-package and
function-level transfer remain future work until their admission contracts
are sound.

Hash exact canonical payload bytes. Preserve admitted outcomes, certainty,
gaps and multiplicity. A v0 manifest binds repository, exact tree (and Git
object format), compiler/profile, ordered unit input/payload hashes and
dependency manifest identities. Full inventory, including deletions, is
required. A snapshot hash identifies the canonical manifest, not a branch.
Never publish incomplete inventories as complete or upgrade unexecuted,
unknown or partial evidence. Proof/coverage receipts and annotations are
separate future payloads.

## PostgreSQL protocol and isolation

The proposed `migrations/postgres/0001_sync_v0.sql` is a fresh-install schema
prototype. It uses a dedicated namespace and repository-scoped composite
keys; it is NOT a deployed migration, authorization policy or complete
publication implementation. First release assumes a database/role shared
only by mutually trusted collaborators. Multiple untrusted tenants require
independently enforced role isolation or a gateway; repository IDs alone
are not authorization. No global cross-repository deduplication.

1. Validate local committed tree, complete unit inventory and bundles before
   staging. Negotiate schema and remote instance identity; refuse unknown
   versions and changed remote identities. Query bounded manifest batches for
   missing hashes. Limit bytes, records, decompressed output and total budget.
2. Upload immutable bundles using idempotent inserts. Compare existing
   payload bytes/hash on duplicates. Insert immutable input->bundle mapping;
   on conflict compare exact existing mapping, reject divergence, never
   overwrite. Incompatible compilers get distinct input keys. A conflicting
   producer is reported, not silently selected.
3. In a short transaction, lock the repository row, validate all referenced
   input/bundle mappings and manifest membership, check branch-ref
   expected revision, insert snapshot and event, update the ref and
   repository publication counter. A failed CAS rolls back publication.
   Retrying a lost response uses a stable operation ID and matching receipt
   (mismatched request is an error). Do not hold a transaction over network
   uploads or compiler runs. SQL schema constraints are only a lower bound:
   publication procedure and roles must enforce completeness/immutability.
4. The per-repository counter is advanced while the repository row is
   locked, in the publication transaction. A rollback consumes no visible
   revision; events are in committed order. Do not use sequence allocation
   or wall-clock times as a pull cursor. A cursor is scoped to remote
   instance, repository, protocol and filter. v0 pulls a full ordered
   repository event stream; later filters need separate cursor semantics.
5. Pull immutable manifests and bundles, recompute hashes, revalidate
   facts-v1 and source/compiler/dependency identities using existing
   admission rules. Stage off the query path. Materialize only snapshots
   compatible with the local checkout; do not change source files or Git.
   Replace complete changed/deleted units and commit cursor, provenance,
   and applicable manifest in the same SQLite transaction. If dependency
   manifest cannot be atomically installed, mark it stale, never current.
   A crash before commit leaves old facts and cursor. Retain pending
   local publications in a durable outbox; retry with the same operation ID.
6. Branch refs use CAS rather than last-write-wins. Divergent Git trees
   coexist; ref updates require explicit reconciliation or verified Git
   ancestry. A remote branch cannot change the local working tree.
   Initially no destructive GC; add retention, leases and safe resnapshot
   after cursor expiration as a separately verified feature.

## Implementation order and qualification

- P0: portable bundle retention + canonical encoder and golden vectors;
  SQLite migration, transactional outbox and staging; source exclusion and
  local checkout validation. Keep existing local commands unchanged.
- P0: optional Rust PostgreSQL adapter (evaluate driver/MSRV and lockfile),
  explicit schema initialization, validated URI/secret reference, TLS and
  timeout tests. PostgreSQL version baseline to be verified; Neon and plain
  PostgreSQL integration runs required. Migration role and runtime role
  privileges documented and tested; no broad automatic schema modification.
- P0: transactional publish with per-repo revision and request receipt,
  manifest verification and compare-and-swap. Implement pull through the
  existing ingest path, not unvalidated SQL into normalized facts tables.
- P0: two fresh clients, offline changes, simultaneous publishers, divergent
  input, stale CAS, duplicate/lost acknowledgement, transaction rollback,
  truncation/corruption, schema mismatch, remote identity mismatch,
  deletion, source-exclusion, secret redaction and permission tests.
  Compare normalized SQLite results to fresh indexing of the exact tree.
- P1: bounded incremental transfers, multiple remotes, CI cache reuse,
  CLI and local MCP sync status (no credential exposure), opt-in auto-sync.
- P1: formal state model of publication order, idempotence, reference CAS,
  cursor safety and atomic local apply. Model checks complement real driver
  and database tests; require executed exact-head CI, not zero-step success.
- P2: function-level reuse when the linked dependency admission and atomic
  refresh contract support it, additional backend adapters (e.g. libSQL)
  only through explicit protocol compatibility and independent tests.

No release claim until actual PostgreSQL and Neon two-device qualification,
including clean-rebuild equivalence and offline recovery. No remote
credentials or database have been provisioned by this RFC.
