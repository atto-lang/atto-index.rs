# Escape sidecar v1 (proposed, experimental)

This is a bounded library-only asserted-graph interface. It does not extend
facts-v1, authenticate a producer, prove typed extraction, authorize storage
placement, or expose CLI/MCP/AQL yet.

The JSON root is an array of nine elements:
1. "atto-escape-sidecar-v1-proposed"
2. qualified function key
3. three lowercase 64-hex digests in source-manifest, producer-identity,
   analysis-scope order (from current_scope_identity)
4. "complete" or "partial"
5. ordered node rows [stable 64-hex allocation ID, kind]
6. edge pairs [holder ordinal, referent ordinal]
7. root pairs [node ordinal, singleton boundary bit]
8. rank rows of exactly seven null-or-u32 entries in ascending bit order
9. canonical graph digest as lowercase 64-hex

Kinds: CLASS, STRUCT, CLOSURE, CAPTURE_CELL. Bits: 1 return, 2 longer-lived
store, 4 suspension, 8 actor/task, 16 foreign/opaque, 32 unknown, 64 deferred.
Limits: 16 MiB input, 65,536 nodes/rank rows, 262,144 edges and roots each.
Array-only structural fields reject ambiguous object keys; endpoint, identity,
rank, shortest-path and snapshot validation precede publication. Stable IDs
are asserted by the producer, not discovered by parsing source text.

The additive SQLite table has one row per owner. A single read/write transaction
checks current validated dependency and fact generation, rejects divergent
graphs at the same generation and commits the bounded payload. A query checks
the current generation, identity and certificate again and remaps path ordinals
to stable IDs. Stale or absent facts are errors, never NO_ESCAPE. A concurrent
refresh may fail a deferred write upgrade; retry against fresh facts. Read
results are valid for the transaction's snapshot, not future generations.
Stale rows are not automatically collected in this initial prototype.

Backend conformance: independently derive typed graphs from actual checked
HIR/MIR; run the public synthetic graph corpus and separate source-driven
guest tests. Compare stable semantic facts, not storage layouts. Independent
ownership, effects, cleanup and placement verification remain mandatory.

Sidecar rows are reclaimed transactionally by SQLite triggers when the fact
generation or compiler refresh identity changes, or when the dependency
snapshot/declarations/consumed fingerprints are inserted, updated or deleted.
A failed enclosing transaction rolls back both invalidation and source changes.
Queries still revalidate even with these triggers; the triggers are storage
hygiene, not a substitute for snapshot checks.
