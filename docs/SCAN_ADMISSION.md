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

### Measuring recovery in release mode

The default workload releases the pinned reader with only two windows left.
The adaptive policy requires three consecutive healthy windows for each
additional slot. Starting at one with a ceiling of four requires at least
nine windows (288 sampled commits) after pressure clears. A short run can
measure the cost of the reduced cap but cannot demonstrate recovery.

Use the optional argument to set the number of windows **after** the pin
is released (1 through 256, default 2). For example, 12 gives 14 total
windows, 448 unit replacements and 896 scans per process.

```sh
cargo build --release --locked --example htap_admission
for mode in 0 1 1 0; do
  ATTO_INDEX_SCAN_LIMIT=4 ATTO_INDEX_SCAN_ADAPTIVE=$mode target/release/examples/htap_admission 12 || exit 1
done
```

The adaptive run prints each window's commit p95 in nanoseconds, passive
checkpoint backlog and resulting cap after timing ends. A decision at the
end of a window can affect only subsequent admissions. Commit p95 covers
SQLite commit alone. The final writer p95 in microseconds includes all
replacement work. A missing frame count indicates an unavailable sample.

The SMT recovery check uses the number of healthy windows remaining,
`3 * (ceiling - cap) - clean` below the ceiling and zero at the ceiling.
It verifies a decrease of one on each healthy window. The Rust regression
exercises every valid ceiling, cap and clean streak at the 2 ms boundary.
An uninterrupted series of healthy windows is an assumption. One pending
frame per window is sufficient to hold the current policy indefinitely.

### Release observations on 2026-12-29

Rust 1.90, locked dependencies, base `529d1e36` with this benchmark
extension, shared host under contention. The short run used the original
example. Both runs used fixed, adaptive, adaptive, fixed order.

| Post-pin windows | Policy | Writer p95 in ms | Reader p95 in ms | Queue retries |
|---|---|---|---|---|
| 2 | Fixed | 42.448, 113.513 | 226.456, 236.746 | 3, 0 |
| 2 | Adaptive | 20.756, 27.281 | 699.339, 843.071 | 76, 118 |
| 12 | Fixed | 50.763, 33.448 | 255.016, 188.046 | 7, 4 |
| 12 | Adaptive | 35.934, 38.827 | 412.060, 443.748 | 64, 66 |

Each number is a separate run. All eight passed generation, exact sum,
permit release, final passive checkpoint and integrity checks. The two
long adaptive runs also checked every cap against an independent replay
of the reported measurements. Both fell to two slots and then one.
Of the 24 post-pin windows, 22 had nonzero backlog, 10 met at least one
pressure condition and only one was healthy. These counts overlap.

The following measurements allow replay of the long adaptive runs.

```text
window=1 commit_p95_ns=7528923 pending=Some(2447) cap=2
window=2 commit_p95_ns=19384010 pending=Some(3791) cap=1
window=3 commit_p95_ns=10334100 pending=Some(210) cap=1
window=4 commit_p95_ns=838832 pending=Some(588) cap=1
window=5 commit_p95_ns=2190788 pending=Some(756) cap=1
window=6 commit_p95_ns=8532586 pending=Some(42) cap=1
window=7 commit_p95_ns=1989678 pending=Some(630) cap=1
window=8 commit_p95_ns=691247 pending=Some(714) cap=1
window=9 commit_p95_ns=1362967 pending=Some(504) cap=1
window=10 commit_p95_ns=5572668 pending=Some(252) cap=1
window=11 commit_p95_ns=1414823 pending=Some(0) cap=1
window=12 commit_p95_ns=5045673 pending=Some(84) cap=1
window=13 commit_p95_ns=1450860 pending=Some(42) cap=1
window=14 commit_p95_ns=937344 pending=Some(126) cap=1
adaptive=true limits=[2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1] retries=64 writer_p95_us=35934 reader_p95_us=412060 elapsed_ms=18917
window=1 commit_p95_ns=7756686 pending=Some(2447) cap=2
window=2 commit_p95_ns=2940480 pending=Some(3791) cap=1
window=3 commit_p95_ns=478214 pending=Some(588) cap=1
window=4 commit_p95_ns=740942 pending=Some(420) cap=1
window=5 commit_p95_ns=8810489 pending=Some(42) cap=1
window=6 commit_p95_ns=2561256 pending=Some(0) cap=1
window=7 commit_p95_ns=1892380 pending=Some(588) cap=1
window=8 commit_p95_ns=3305105 pending=Some(168) cap=1
window=9 commit_p95_ns=2621600 pending=Some(630) cap=1
window=10 commit_p95_ns=12286210 pending=Some(84) cap=1
window=11 commit_p95_ns=18262495 pending=Some(42) cap=1
window=12 commit_p95_ns=13200081 pending=Some(84) cap=1
window=13 commit_p95_ns=5975701 pending=Some(252) cap=1
window=14 commit_p95_ns=279344 pending=Some(1344) cap=1
adaptive=true limits=[2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1] retries=66 writer_p95_us=38827 reader_p95_us=443748 elapsed_ms=22405
```

Holding these samples fixed, replay with the same pressure conditions
and 2 ms recovery threshold. Vary the allowed pending frames across
0, 128, 256, 512, 768 and 1,023, and require either two or three
consecutive qualifying windows. None of those 12 combinations restores
four slots on either trace. Even with 768 frames and two windows,
both traces reach only two slots after the pin. An offline replay
cannot predict how admitting additional readers would change later
measurements. These data do not justify raising the backlog threshold.
Keep adaptive operation opt-in. Repeat under controlled CPU and storage
load before choosing a policy based on writer latency.

### Optional recovery under reader demand

Set `ATTO_INDEX_SCAN_ADAPTIVE=drain` with a scan ceiling to try a
single extra slot when readers are delayed and the WAL is draining.
The default and modes 0 and 1 retain their existing policies.

The current window must contain an admitted or timed-out queue wait
of at least 50 ms. Cancelled and expired controls do not count. The
two latest completing writers must report the same nonempty database
path, commit p95 at most 2 ms in both windows, and known pending frames
falling from below 1,024 to at most 512. A qualifying transition adds
one slot at most, resets the clean streak and respects the ceiling.
Normal pressure still takes priority. Changing paths clears the clean
streak in drain mode. Ordinary three-window growth remains available.

The queue, wait samples and commit latencies are process-wide. Path
equality is a tuning hint and cannot identify a database incarnation.
Use separate hosts for independent workloads. No result validation or
publication decision relies on this signal. The wait maximum resets
when checkpoint sampling finishes. `scan_status()` exposes the last
window maximum and whether accelerated recovery occurred. This policy
does not guarantee a latency bound.

Run the extended example with mode `drain` to check each decision.
Run `z3 formal/drain_admission.smt2 | diff -u formal/drain_admission.expected -`
for the one-step model. It assumes trusted measurements, with regular
growth constrained separately. It makes no timing or fairness claim.
