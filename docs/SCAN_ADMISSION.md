# Analytical read admission

Set `ATTO_INDEX_SCAN_LIMIT=2` before starting a host to try two concurrent database-backed MCP tool calls. Leave the variable unset to preserve existing behavior. The first participating operation reads the configuration once per process. An invalid limit rejects these calls until the process restarts. The allowed range is 1 through 64.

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

## Optional feedback and checkpoint sampling

Start the host with both variables to enable feedback. The limit is the ceiling.

```sh
export ATTO_INDEX_SCAN_LIMIT=4
export ATTO_INDEX_SCAN_ADAPTIVE=1
```

Omit the second variable or use `0` for a fixed limit. The configuration is read once, on the first participating operation or status call. An invalid combination rejects gated reads and status calls. It never vetoes publication.

The controller samples successful SQLite commits that changed rows on file-backed connections. The covered APIs are unit replacement, refresh, removal, dependency publication and combined publication. Combined publication counts once. Direct SQL, other processes, in-memory stores, rollbacks and write-free retries do not contribute. The measured interval is the SQLite commit call, including any SQLite-managed checkpoint. It excludes lock acquisition, transaction preparation and the extra passive checkpoint. The publishing caller still incurs that maintenance time.

After 32 samples the completing writer attempts one passive checkpoint, outside the transaction and the queue mutex. Concurrent writers skip sampling while that check is in progress. The window pools commits across stores in the process. WAL feedback describes only the completing writer's database. Use separate processes if workloads require independent limits.

| Observation | Next limit |
|---|---|
| Commit p95 at least 5 ms, at least 1,024 pending frames, busy or failed checkpoint | Halve, rounded down, minimum one |
| Three consecutive windows with p95 at most 2 ms and zero pending frames | Add one, up to the ceiling |
| Other results | Hold the limit and clear the recovery streak |

These are experimental thresholds. The p95 is the 31st smallest duration in a window of 32. Existing readers finish normally after a reduction. The queue admits no new readers until active usage falls below the new limit. No timer runs without writes. Sampling does not expire an existing snapshot, guarantee a WAL size bound or change the result of a committed write.

`atto_index::scan_status()` returns the ceiling, current limit, active and waiting counts, completed windows, and the last completed window's p95 and pending frames. Missing frame counts mean no measurement, busy or error. Use the window count to distinguish startup. This is a process-local observation, not a durable receipt.

```sh
cargo test --locked --lib scan_admission
cargo test --locked --test adaptive_admission
z3 formal/adaptive_admission.smt2 | diff -u formal/adaptive_admission.expected -
```

The SMT model covers one control step and a subsequent admission. It allows existing permits above the lowered cap during drain. It does not establish timing, system-wide fairness or a Rust refinement proof.

## Host-controlled snapshots

Create one `atto_index::QueryControl::new(absolute_deadline)` per request using
`std::time::Instant`. Pass it to `mcp::call_tool_controlled` for MCP dispatch
or `Store::read_snapshot_controlled` on a read-only store for a synchronous
callback. A second thread can call `cancel()` on a clone. Cancellation is
one-way. Use a fresh control for unrelated work. The host supplies the signal.
The stdio transport does not consume cancellation notifications here.

Admission, execution and result delivery share the deadline. The normal 250 ms
queue timeout still applies. Controlled waiters check cancellation at intervals
of at most 10 ms plus scheduling delays. SQLite polls every 1,000 VM operations,
including inside existing query budgets. Materialization charges also poll.
Call `control.check()?` in long custom Rust loops. Busy waits, blocking I/O
and arbitrary callbacks can delay release. Late results are discarded when the
callback returns. This is a cooperative deadline, with no background watchdog.

Use one outer controlled call per thread. Do not recursively acquire admission
or install another SQLite progress handler in callbacks. The controlled scope
owns the connection's hook and clears it on exit. Existing entry points keep
their previous behavior outside that scope.

## Reproduce a fixed and adaptive comparison

Run on an otherwise idle host with a disk-backed temporary directory.

```sh
cargo build --locked --profile test --example htap_admission
for mode in 0 1 1 0; do
  ATTO_INDEX_SCAN_LIMIT=4 ATTO_INDEX_SCAN_ADAPTIVE=$mode target/debug/examples/htap_admission || exit 1
done
```

Each process creates a fresh WAL database with FULL synchronization and automatic
checkpointing disabled. Four phases each start eight reader threads and one
writer together. Each reader sums 100,000 synthetic integers eight times,
checking the exact sum and snapshot generation. Each phase alternates the two
pay fixtures for 32 real unit replacements. A separate reader pins the first
two phases with 1,100 pages of padding to force WAL pressure. The run checks
the first two limit decisions, final generation, permit release, WAL drain
and database integrity. Overlap depends on scheduling.

Nearest-rank p95 measures whole replacement calls and whole read requests.
Readers retry only queue timeouts under the same five-second deadline.
Elapsed time includes thread setup, the padding write and intermediate checks.
This debug-profile stress test does not measure production grouped counts.
