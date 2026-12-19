# Maintain incremental backlinks alongside compiler facts

Draft design · NOT_EXECUTED

Implement the projection side of [the graph and index proposal](https://github.com/atto-lang/atto-common-source/pull/472) in a separate SQLite schema. Keep the compiler's existing facts and certainty vocabulary intact. Studio owns source documents. A document link to a symbol records a mention and cannot create a call, effect or ownership fact.

## Proposed records

- Store document identity as workspace plus stable ID. Track path, revision and content digest separately. Reject duplicate live identities.
- Key an edge by source ID, kind, source span and target reference. Store resolution status and provenance. Index by target for backlinks and by unresolved reference for later repair.
- Publish a generation with the vault revision, compiler snapshot, schema and resolver version. Report missing compiler coverage explicitly.

## Updating one document

At revision 7, A mentions symbol S and links to B. At 8, A links to C and still mentions S. Within one transaction remove the old outgoing rows for A, insert its parsed edges, update unresolved references, and advance the watermark. The reverse lookup for B loses A while C gains A. A concurrent reader sees one complete generation. A failed parse keeps the prior generation marked stale.

On rename, preserve ID links and revisit path references to both names. On symbol removal, invalidate dependent mentions using the reverse index. On a source gap or incompatible resolver, build from a pinned snapshot, replay contiguous deltas and swap atomically. Bound rebuild work and release abandoned generations after their readers exit.

## Query and test contract

Apply current workspace and endpoint permissions before traversal, counts and snippet generation. Bind page cursors to generation, scope and query. Invalidate on policy change. Use a visited set and enforce node, depth and byte budgets.

Compare sorted authorized edges from incremental updates with a clean rebuild after edit, rename, target deletion, duplicate delivery, cyclic links and interrupted publication. Assert that document changes alone leave compiler call counts and certainty unchanged.

## Prevent slow readers from retaining unbounded storage

[SQLite WAL checkpointing](https://www.sqlite.org/wal.html) can be limited by an old read transaction. End read transactions before waiting for an IDE or model client. Copy a bounded page into owned storage. Bind its continuation to a generation and return a restart outcome if no longer available.

Set independent caps for SQLite connections, page caches, prepared statements, mapped files, temporary sort storage, WAL bytes and old generations. Reserve staging space before a rebuild. Track the oldest reader and checkpoint progress. At pressure, refuse new long reads, cancel overdue queries and run incremental checkpoint work between batches. If progress stops, pause writes before exhausting reserved disk headroom. Never delete a live WAL manually.

Exercise a paused reader while updates repeat, then disconnect the reader. Require a bounded refusal before exhaustion, successful checkpoint after actual reader retirement and identical edges after reopening. Distinguish file capacity kept for reuse from live pages.
