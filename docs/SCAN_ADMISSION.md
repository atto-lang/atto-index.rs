# Analytical read admission

Set `ATTO_INDEX_SCAN_LIMIT=2` before starting a host to try two concurrent database-backed MCP tool calls. Leave the variable unset to preserve existing behavior. The first database call reads the configuration once per process. An invalid limit rejects these calls until the process restarts. The allowed range is 1 through 64.

The limit covers all database-backed typed MCP calls, including inexpensive lookups. AQL adapters resolve their target before admission. Discovery tools that do no SQLite work bypass the queue. Direct library reads, independent processes and writers do not share this limit. A serial server cannot gain parallelism from this switch.

Each process has one queue across stores. Up to 64 requests may wait in arrival order for 250 ms. The queue returns an error on overflow or expiration. Callers should bound retries and use backoff. A waiting request has no new read transaction. Once admitted, normal query budgets still apply. The wait deadline does not terminate a running query. Dropping the permit on return or unwind frees a slot.

## WAL maintenance

On a writable WAL store call `store.checkpoint_passive()` from a maintenance task outside a transaction. This attempts one checkpoint on the main database. A successful call can report a nonzero backlog while a reader holds an old snapshot. `Checkpoint::Busy` has no reliable counts. The method rejects read-only, non-WAL and in-transaction use.

`pending()` reports frames remaining to copy. It cannot predict disk use or prove that a WAL file was truncated. Track repeated high readings alongside writer latency and storage headroom. A checkpoint error after a successful publication does not invalidate that commit. This API leaves SQLite automatic checkpoint configuration unchanged and never forces readers out. Hosts decide when to sample.

## Local checks

```sh
cargo test --locked --lib scan_admission
cargo test --locked --lib wal::tests
cargo test --locked --test wal_recovery
ATTO_INDEX_SCAN_LIMIT=2 cargo test --locked --test mcp --test aql_preview
z3 formal/scan_admission.smt2 | diff -u formal/scan_admission.expected -
```

The SMT file checks single mutex-protected transitions, including overflow controls. It assumes the mutex serializes state transitions. Thread scheduling, eventual service and correspondence to compiled Rust are outside the model. Process-exit recovery checks exercise SQLite WAL replay, not power loss or hardware failure.
