# Vector search and semantic knowledge graph — v1 foundation

Status: experimental host library API, not yet CLI/MCP or release qualified.

Keep compiler facts authoritative. Embedding similarity is an unverified retrieval
signal, never a call edge, ownership fact, proof, or merge authorization.

## Implemented slice
- Dedicated operator-selected SQLite file (recommended .atto/index/vector.sqlite).
- Caller-supplied embeddings of concepts, files, symbols, commits, PRs, tests,
  specifications, proofs and repositories.
- Explicit repository, immutable Git commit, model/revision/template/dimensions;
  content input digest and entity key. Caller identity/digest assertions are not
  authenticated. No external network access or automatic source disclosure.
- Immutable snapshot/profile publication in a transaction, exact cosine top-k,
  stable kind/key tie breaks, nonfinite/zero/dimension rejection, missing versus
  empty publication distinction, finite row/component/result budgets.
- No new dependencies, compiler-runtime linkage or guest GC/JIT requirement.
- Reference tests for rank, isolation and rollback. Execution must be established
  by actual current-head CI. This is not a general resource sandbox or ANN index.

## Next integration
1. Extract canonical entities from compiler facts and Git objects, pin provenance
   to repository identity, commit, blob, path, span and qualified symbol. Derive
   stable content digests from actual canonical bytes, not caller assertions.
   Use Git's exact history and rename evidence; preserve historical entities.
2. Introduce EmbeddingProvider abstraction with pinned weights/tokenizer,
   dimension, pooling, input template and model role; local inference default,
   explicit opt-in remote providers with workspace policy. Persist model
   fingerprint and cache by canonical input hash and profile; reuse unchanged
   content across commits and rename-independent chunks where appropriate.
3. Publish immutable generation-bound vector inventories incrementally; reject
   stale results, incomplete coverage, concurrent replacement and source/model
   mismatch. Separate source, history and inferred relation provenance. Support
   explicit deletion, retention and model migration without altering static facts.
4. Build graph edges (defines, imports, calls, changes, tests, documents,
   supersedes, proves) from facts and Git; similarity edges remain SUGGESTED with
   model, score and source. Scope/ACL enforcement before retrieval and expansion.
5. Combine exact identifiers, FTS5, vector candidates and bounded graph expansion
   with rank fusion. Add explicit allowlisted multi-repository snapshots; do not
   silently search another workspace or mix model spaces. Exact search is the
   differential oracle; add ANN only when measured scale justifies it.
6. Expose typed CLI/MCP search, related concepts, history and evidence-bearing
   context queries. Missing/stale vectors must be surfaced; lexical and graph
   queries still work offline without embeddings. No arbitrary provider commands.
7. Qualify incremental vs clean equivalence, no-op writes, deletion, rename,
   rebase, model change, cancellation, rollback, deterministic ranking, exact
   versus ANN recall, bounded graph traversal, ACL isolation and real semantic
   retrieval benchmarks. Include both natural language and code queries.

Example future interface (not implemented):
```sh
atto index embed --provider local
atto index search "actor heap ownership transfer"
atto index related-concepts "suspension"
atto index history "mailbox admission"
```

## Content-addressed provider API

`publish_inputs` hashes the exact caller-canonicalized input bytes and accepts an
operator-supplied `EmbeddingProvider`. Cache keys include repository and full
profile; repeated content within a batch or across Git revisions avoids inference.
The provider lane's cache is separate from arbitrary caller-supplied vectors in
`publish`. Cache inserts and the complete immutable snapshot publication share one write
transaction; provider failure or conflicting concurrent cache writes abort
publication. Input bytes are not stored. The caller must pin provider identity. Identical inventory retries are no-ops;
divergent retries for a pinned commit/profile reject instead of rewriting history. No remote provider is built in.
Cache retention/eviction, explicit rebuild/retirement IDs, verified Git extraction and
model manifest verification remain open. The cache is not globally size-bounded.

## Declaration projection and suggested links

`vector_entities::declarations` checks supplied source bytes against the facts-v1
source digest and projects signatures and ordered parameters into a versioned
backend-neutral input. Producer identity, spans and bodies are not part of this
narrow template. This is not whole-function semantic parity; compiler and Git
provenance remain caller obligations. Use the template constant in the embedding
profile. The related-entity API reads an anchor and candidates in one SQLite
snapshot, returns cosine neighbors across entity kinds, excludes self, and never
implies a verified graph edge. No CLI or model adapter yet.

## Qualification inventory

The Rust integration test `tests/vector_projection.rs` compares the five
checked-in Rust/Java fixture pairs (16 declarations) and checks actual source
bytes, rejects wrong source, and enumerates 324 two-publication histories against
the real VectorStore. These tests are pending exact-head execution. An independent
synthetic SQLite model executed 5,832 length-three histories (17,496 transitions,
6,480 divergent rejects, 810 identical retries, 10,206 first publications).
This reference model is not proof of Rust execution, full compiler parity, or
arbitrary concurrent schedules. The checked-in pair comparison is not a new
compiler run. The seven-backend gate remains separate; extend its declaration
projection with this template once the relevant integration branches land.

The abstract transition proof in `formal/vector_publication.smt2` was checked
with local libz3: six invariant counterexample queries UNSAT and two mutant
controls SAT. The model assumes atomic publication and correct inventory equality;
it does not establish that production Rust/SQLite refines the transition or that
arbitrary provider callbacks and concurrent writers are correct.

## Offline lexical-vector baseline and hybrid rank fusion

`vector_retrieval::LocalHash` is a dependency-free deterministic ASCII token
count embedding, pinned to model `atto-ascii-token-hash` and revision
`sha256-count-v1`. It can run offline through the provider API. This is a
lexical collision-prone baseline, not a learned semantic model. Non-ASCII-only
queries reject. Neural/local model adapters remain open. Its cache profile must
not be reused for learned models. Query and documents must use the same profile.

`vector_retrieval::fuse` combines up to eight already-authorized ranked lists
using integer reciprocal-rank fusion, stable kind/key tie breaks, bounded input
and duplicate rejection. It performs no graph traversal, ACL or source lookup;
callers must supply lists pinned to the same authorized scope. It is a ranking
primitive, not yet a CLI/MCP hybrid search engine. Rust tests added, not executed.

Independent reference execution: 4,096 three-channel rank histories, 1,280
ASCII token-hash cases and all 999 adjacent rank contributions passed. Local
libz3 returned UNSAT for four abstract sum invariant counterexample queries
and SAT for the omitted-channel mutant. See `formal/vector_rank_model.py`
and `formal/vector_rank.smt2`. These are reference results only, not a Rust
refinement proof or retrieval-quality benchmark.

## Git-pinned source extraction

`vector_git::file` reads a literal regular file from an exact full Git commit,
not the working tree. It rejects symbolic refs, noncanonical paths, ambiguous
records, symlinks, submodules, unresolved LFS pointers and oversized outputs;
rehashes blob bytes with Git and derives a SHA-256 source digest. It exposes a
file input and provenance receipt. The repository identity remains operator
supplied; a trusted local Git executable and object database are required.
This is not independent verification of the entire commit/tree object chain.
No network or checkout is requested. Output is bounded, elapsed time is not;
a process watchdog and persistent provenance bindings remain pending.

`vector_git::commit` rehashes the raw commit object, extracts the tree identity
and raw message, and exposes the message as a commit embedding input without
author/signature metadata. It does not verify parent ancestry or enumerate diffs.
`declarations_for_file` checks the logical unit path and source digest against
an extracted file before projecting compiler declarations. Rust integration tests
cover pinned history, literal paths, LFS/size rejection and source binding;
execution remains pending. A separate synthetic Git CLI reference exercised
6 positive and 11 rejection cases locally (not production Rust execution).

The finite design model `formal/vector_provenance_model.py` enumerates all
1,024 combinations of binary repository, commit, path and digest identities,
and facts path/digest. Both normal and optimized Python execution passed:
16 accepted states, 240 digest-only mutant witnesses and 16 commit-blind
mutant witnesses. The model specifies the intended admission contract, not
production refinement: persistent repository/scope binding is still missing.

## Persistent typed graph foundation

A complete canonical graph manifest is stored in the vector SQLite database,
keyed by the exact repository/commit/model/revision/template/dimensions.
Graph publication requires all vector entity keys and input digests to match;
identical retries are no-ops and divergent retries reject. File/symbol source
receipts contain path/blob/source SHA-256; commit receipts bind the pinned commit
and tree; other entities carry a record digest. These are caller assertions,
not independent Git/compiler/proof authentication. The graph is published in a
second transaction after vectors: missing graph is explicit, and combined
publication is not atomic yet. Directed BFS has stable order, depth/visit caps,
cycle protection and no cross-scope traversal. Suggested edges are opt-in and
similarity cannot be labelled as nonsuggested. Neither edge class certifies a
proof. The canonical manifest format prioritizes correctness over indexed
adjacency performance; normalized adjacency and federation are future work.

The preferred `publish_inputs_with_graph` entry point validates the complete
input-digest inventory before inference and commits the vector inventory, cache
and graph in a single SQLite transaction. A standalone `publish_graph` remains
available for attaching metadata to an already published immutable inventory.
Graph edges can be retrieved with their evidence class and digest, or walked
with explicit suggested-edge opt-in. The Rust integration test covers atomic
admission, replay, cycle protection, scope isolation and budget overflow;
execution remains pending.

`hybrid_graph_search` integrates exact cosine candidates and explicitly anchored
graph BFS via the existing integer rank fusion primitive. Both channels use the
same SQLite read transaction and exclude the anchor. Graph traversal is bounded
and suggested edges remain opt-in; overflow fails rather than returning a silent
partial ranking. FTS5 and automatic query-to-anchor selection remain open.

## Graph reference qualification

Independent finite graph models enumerated 52,488 bounded walk cases over
three nodes and six possible directed edges (absent, asserted, suggested).
All distances matched an independent frontier oracle; 5,589 cases exceeded the
requested visit budget. The checked-in `formal/vector_graph_model.mjs` was
executed in a JavaScript isolate. A separate local synthetic SQLite model
passed 512 two-action publication transitions, including rollback and
conflicting replay. These are not executions of the production Rust code.
The production integration test also covers two-channel ranking; native Rust
execution remains pending.

## Scoped lexical and hybrid retrieval

The lexical reference lane uses FTS5 over entity keys in a bounded ephemeral
in-memory database, rebuilt from one pinned vector inventory. It stores no source
text and does not mix BM25 statistics across repositories or commits. Literal
alphanumeric tokens are quoted and OR-combined; no raw MATCH expressions are
accepted. This is identifier/path retrieval, not full source-text search.
`hybrid_search` fuses vector and lexical ranks, plus an optional explicit graph
anchor, under one SQLite read transaction. `open_readonly` never creates or
migrates the persistent database. Learned embedding models, source-text indexing,
indexed adjacency and performance qualification remain open.

## Local CLI vertical slice

```sh
atto-index vector embed DB REPO_ID REPO_DIR COMMIT DIM PATH...
atto-index vector search DB REPO_ID COMMIT DIM QUERY K
atto-index vector related DB REPO_ID COMMIT DIM KIND KEY K
atto-index vector graph DB REPO_ID COMMIT DIM KIND KEY DEPTH LIMIT
```

The embed command pins an explicit selection of regular Git files and the commit
message, stores provenance and publishes vectors plus an initially edgeless graph
atomically. It does not assert that a commit changed every selected file. It uses
only the offline token-hash provider, which rejects input without ASCII tokens.
Use a dedicated vector database. A changed file selection for the same profile
and commit rejects instead of replacing history. Search is read-only and ranks
cosine plus scoped FTS5 keys; related results are suggestions, graph traversal
excludes suggested edges. The top-level `atto index` dispatcher, neural models,
automatic graph edge production and MCP/AQL are not implemented by this slice.

The independent FTS5 model in `formal/vector_lexical_model.py` was executed
locally in normal and optimized Python: 279 checks per mode. It tests scoped
ranking under unrelated corpus changes, Unicode and literal query treatment,
exclusions, read snapshots, read-only access and query budgets. The production
Rust/CLI integration tests are in `tests/vector_lexical_cli.rs`; they are not
executed by that Python model and remain pending native qualification.

## Compiler-derived graph projection

`vector_facts::project` consumes a selected Git-pinned file and existing
facts-v1 JSONL, validates the logical path/source digest and accepted outcome,
then produces declaration symbol inputs, source provenance, file DEFINES
symbol edges and EXACT unit-local direct CALLS edges. Each edge carries the
exact supplied fact-stream SHA-256. Duplicate call sites collapse to one edge.
Builtin, spawn/send, uncertain, external and self-call rows are counted as
omitted; no completeness or reachability claims follow from missing edges.
Compiler metadata is self-reported, not authenticated. This projection does not
replace compiler dependency receipts or canonical CFG/SSA evidence. It requires
the file node to be included in the same atomic graph/vector publication.

The local CLI now supports a distinct immutable facts profile:
```sh
atto-index vector facts embed DB REPO_ID REPO_DIR COMMIT DIM PATH FACTS.jsonl [PATH FACTS.jsonl ...]
atto-index vector facts search DB REPO_ID COMMIT DIM QUERY K
atto-index vector facts related DB REPO_ID COMMIT DIM KIND KEY K
atto-index vector facts graph DB REPO_ID COMMIT DIM KIND KEY DEPTH LIMIT
```
The facts profile uses the same offline lexical hash model but a different input
template, so a prior raw-file publication cannot be silently overwritten. Facts
are local operator-supplied files and compiler metadata is not authenticated.
The command reports per-unit source and facts digests, producer identity and
omitted call counts. It publishes all selected files, symbols, commit and edges
atomically; it does not claim whole-repository coverage. No remote service.

`atto-index vector facts edges DB REPO_ID COMMIT DIM K` returns up to K
nonsuggested edges with relation and fact-stream digest, with explicit total and
truncation. The same exact scope/profile cannot be republished with different
fact-stream evidence even if topology matches; separate producer publications
and authenticated receipt storage are future work. Independent JS projection
of five checked-in Rust/Java pairs matched 16 declarations, 11 unique local
call edges and two omitted call records per backend. The abstract finite JS
model tested 480 combinations, 1 admitted and 23 witnesses for a weaker
call rule; these are reference checks, not native compiler or Rust execution.

An additional native CLI regression covers prepublication rejection of wrong
source digests, separate raw/facts profiles, pinned edge evidence, idempotent
replay and rejection of divergent producer evidence. It is committed but has
not run in the current runner-blocked environment.

## Persistent producer receipt (facts profile v2)

The previous graph stored fact-stream digests only on edges, so an accepted
unit with zero declarations had no durable compiler receipt. The v2 facts
profile records the exact fact digest and declared compiler name/version/OID
on every file node, including empty units. This remains self-reported evidence,
not compiler authentication. Changed receipts reject immutable replay even when
there are no edges. The old v1 profile is not silently migrated. Raw-file
publication is unchanged. Query receipts using
`atto-index vector facts receipts DB REPO_ID COMMIT DIM K`.

Independent abstract receipt model: 9216 pair comparisons, 96 identical
pairs, 1632 divergent receipts admitted by a weaker edge-only model,
including 1104 without edges. The model logic was executed in a JS
isolate; this is not Rust refinement. A separate focused native workflow
runs all five vector integration test binaries without relying on the unrelated
AQL reference gate; it does not replace required CI. Native tests pending.

The abstract unbounded-identity SMT model `formal/vector_receipt.smt2` was
executed locally using libz3: five UNSAT counterexample checks and one SAT
legacy empty-edge mutant. It proves only the equality admission rule with
uninterpreted identities, not digest collision resistance, producer authenticity
or production Rust refinement.

## Exact direct-parent history comparison

`atto-index vector changes REPO_DIR PARENT CHILD PATH...` compares at most 128
explicit literal paths across a direct parent edge, including a chosen merge
parent. Both commit objects are rehashed and the parent is checked against the
child's raw commit headers. The trusted Git tree lookup distinguishes absent,
unchanged, added, deleted, content, mode and combined content/mode changes.
Nonregular entries fail closed; duplicate paths and symbolic refs reject.
This is tree metadata only: blob contents, LFS resolution, complete diff,
rename identity and changed symbol bodies are not verified. No persistent graph
edges are inferred from this command. No database or working tree is modified.

Local independent real-Git command reference: 28 checks passed in synthetic
SHA-1 and SHA-256 repositories, including all seven change classes, exact
commit rehash, parent membership, dirty working tree independence, symlink
rejection and non-parent exclusion. The finite JS classification model checked
50 abstract cases (25 non-parent denials) and all seven change classes. These
are independent reference checks, not native Rust execution. Rust integration
regression and focused workflow include the new history API.

The abstract SMT history model `formal/vector_history.smt2` independently
checks classification range, unchanged and absence predicates, inverse
classification and direct-parent admission. Five counterexample queries
returned UNSAT; a mode-only change with equal blobs returned SAT as a
negative control for blob-only classification. This is an abstract theorem
about the stated rules, not a Rust refinement proof or Git authenticity proof.

### Compiler receipt consistency

Graph admission and readback now check source blob and SHA-256 consistency
between symbols and their file receipts, and bind nonsuggested DEFINES and
source-local CALLS edges to the corresponding facts digest. This only checks
consistency where SourceFacts receipts are present. It is not compiler
identity authentication, edge completeness, or a validation of arbitrary
cross-file dependencies. A mismatched receipt rejects the publication.

## Parent-specific history graph

`atto-index vector history PARENT embed DB REPO_ID REPO_DIR CHILD DIM PATH...`
indexes explicitly selected live child files and the child commit message. It
rehashes child blobs, stores both tree identities and prior regular-entry
metadata, and emits CHANGES edges only for added/content/mode changes. A
canonical evidence digest binds the repository, parent/child/tree identities,
path, prior/current entries, source SHA and change classification. Graph reads
and writes recompute the digest and require the exact nonsuggested CHANGES
inventory. Parent-specific templates prevent different merge parents from
replacing one another. Queries use `vector history PARENT search|related|graph|edges`.
Deleted or absent selections reject; use the nonpersistent `vector changes`
query to inspect them. The parent blob bytes are not rehashed, and neither Git
store authenticity nor source-independent proof is claimed. The provider is
still the offline lexical baseline, not learned inference.

The library validates the history parent against the profile, requires exactly
one history commit receipt, and rejects nonhistory nodes in that profile.
Compiler-facts v2 symbols require corresponding file receipts. The history
profile exposes stored parent/current metadata through the receipts query.
Native graph tests cover missing and mismatched change edges, incorrect parent
profiles, immutable replay and compiler source/edge mismatch. The finite
reference model checks 48 states (2 valid, 22 weaker-rule counterexamples).
Native tests are pending.

The independent symbolic history-binding contract in
`formal/vector_history_binding.smt2` returned five UNSAT counterexample
queries and one SAT mismatched-digest negative control with libz3. This
assumes digest identity equality and proves the abstract admission predicate,
not Rust refinement, hash collision resistance or Git authenticity.

## Declaration-level historical comparison

`atto-index vector declaration-changes REPO_DIR PARENT CHILD PATH BEFORE_FACTS AFTER_FACTS`
compares one regular file present in both direct-parent revisions. Both blobs
are rehashed and both facts streams checked against exact source/path and
accepted outcome. The declared compiler name/version/full revision must match;
missing revision rejects. The result gives added/removed/changed_projection/
unchanged_projection and both canonical declaration digests, ordered by key.
Equal source with contradictory declaration projections rejects instead of
reporting a historical change. The facts digests and producer metadata are
returned, not independently authenticated. This does not compare function
bodies, certify completeness, identify renames, or establish equal compiler
flags. No persistent graph mutation. Native qualification pending.

The independent finite model executed 5,832 comparisons in each of normal
and optimized Python; 756 admissible cases and 702 equal-source contradictory
projection cases were identified. The Rust Git regression covers projection
changes, additions/removals, body-only changes, wrong receipts, producer drift
and equal-source disagreement. It is committed but not yet executed.

The symbolic array model `formal/vector_declaration_history.smt2` was executed
with libz3 (five UNSAT, two SAT). Negative controls show contradictory
same-source declarations and changed source with unchanged projection. These
are abstract admission/classification properties, not Rust refinement or
body-equivalence proofs. Independent JS comparison of the five checked-in
Rust/Java fixture pairs (16 declarations) produced identical classifications
for 48 synthetic canonical projection mutations (add/remove/suspension flip).
Those mutations are not regenerated compiler facts or actual source changes.

## Qualification and evidence-profile closure

The focused workflow now checks out the exact pull-request head (or push SHA),
verifies the index tree and tracked worktree, and runs vector library unit tests
as well as the integration binaries. The reserved facts v2 and parent-specific
history profiles reject vector-only writes. Vector, related and lexical reads
validate the required graph and inventory in the same transaction. Every symbol
bound to a compiler file receipt requires its nonsuggested DEFINES edge.
This closes missing-receipt admission, not producer authentication. Older
incomplete publications fail closed; a valid graph can be attached explicitly.
Native qualification remains pending.

The independent SQLite reference in `formal/vector_receipt_read_model.py`
executed 76 checks in each of normal and optimized Python, including 72
inventory/scope cases and four WAL snapshot/rollback checks. This uses a
simplified schema and is not production Rust execution or a refinement proof.

The symbolic receipt-read model `formal/vector_receipt_read.smt2` executed
with libz3: four UNSAT counterexample checks and two SAT compatibility/failure
witnesses. The model assumes abstract inventory equality; it does not prove
Rust refinement, compiler authenticity or SQLite crash safety.

### Reserved evidence relation vocabulary

The facts v2 profile admits nonsuggested DEFINES (file to symbol) and CALLS
(symbol to symbol) only; history v1 admits nonsuggested CHANGES (commit to
file) only. Unsupported asserted relations reject before inference or graph
attachment and on stored graph readback. Generic graph profiles retain the
existing relationship vocabulary. Suggested edges remain marked as such.
This is an admission boundary, not independent proof of edge truth or compiler
authenticity. Native regressions are added but not yet executed.

Independent finite vocabulary reference: 6,318 cases in each of normal and
optimized Python, 4,215 vocabulary-admitted and 2,103 rejected unsupported
asserted combinations per execution. This checks only the vocabulary rule,
not full graph admission (self edges, digests, inventory and source checks),
producer authenticity or Rust refinement.

The symbolic datatype model `formal/vector_relation.smt2` was executed locally
with libz3: four UNSAT and two SAT results. It checks the abstract vocabulary
boundary and ordinary/suggested compatibility, not production refinement.

## Actual-DDL SQL reference qualification

`formal/vector_sql_schema.py` extracts both vector DDL strings from the Rust
source files and executes them against SQLite. It independently exercises
transaction rollback at four stages, foreign keys, composite key isolation,
cache-conflict rollback, blob-length checks, WAL read snapshots and cascade
behavior. Local execution against the reproduced production DDL passed 29
checks in both normal and optimized Python (SQLite 3.46.1). The test uses
an independent SQL transaction implementation and explicitly enables WAL;
this does not establish Rust execution, Rust transaction refinement, or that
the production open method enables WAL. Focused CI runs it on the exact
checked-out source before native qualification.

The expanded DDL test separates malformed cache inserts from conflicts by using a fresh repository key; it independently tests entry blob length and invalid snapshot dimensions. The final model passed 34 checks in each Python mode. `formal/vector_cache_key.smt2` models exact cache and snapshot key equality. Local libz3 returned three UNSAT and three SAT results, including cross-commit reuse and separation witnesses for repository and dimension omissions. This is a key-model theorem, not a proof of production Rust or SQLite internals.

## Source-bound checked-in compiler fixture qualification

`formal/vector_fixture_parity.mjs` independently checks the exact source
SHA-256, logical path, declared producer, accepted outcome, ordered parameter
inventory, canonical declaration input digests and exact local call topology
for five existing Rust/Java fixture pairs. The core audit function ran against
all ten fetched fact streams in a JS isolate using an independently checked
ASCII SHA-256 implementation: 16 matching declarations, 11 matching distinct
call edges, two omitted calls per backend and 40 rejected negative controls
(stale source, wrong path, wrong producer and missing parameter). The
committed Node wrapper uses native SHA-256 and is scheduled in focused CI.
This is existing-fixture parity, not fresh compiler execution or Rust refinement.

The fixture wrapper rejects non-lossless UTF-8 before hashing, so decoding
cannot substitute replacement characters for source bytes. The focused
workflow runs reference checks before Rust toolchain setup, preserving their
separate evidence if toolchain installation fails. Neither is a substitute
for executed native qualification.

## File-backed journal qualification

The production writer now explicitly requests SQLite WAL and rejects a
non-WAL response for file-backed databases. Explicit `:memory:` stores retain
SQLite's memory journal. FULL synchronous and foreign keys remain enabled.
Read-only open does not change the journal. The native unit regression uses
independent connections to check actual WAL configuration and publication
visibility across a pinned read transaction. An independent Python SQLite
3.46.1 check passed nine journal/snapshot/read-only checks locally. Native
Rust execution is still pending; this does not prove crash durability or
support for every filesystem. WAL requires a suitable local filesystem.
