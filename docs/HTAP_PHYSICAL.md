# Physical WAL census and reader concurrency

All runs used disk-backed SQLite 3.55.0 with WAL and synchronous FULL on a shared host. Other builds and scans overlapped. These are single-host observations with varying baseline latencies. The compact synthetic tables exclude compiler costs, full AttoIndex records, joins and production indexes. The native grouped publication test separately exercises the real refresh transaction.

## Reproduction

Run from the repository root with an existing disk directory and at least 10 GB free. Each process removes its own scratch databases. The final result is emitted only after integrity validation.

```sh
python3 formal/htap_physical.py /path/to/disk 1000 5000
python3 -O formal/htap_readers.py /path/to/disk
python3 -O formal/htap_readers.py /path/to/disk --paired
cargo test --locked --lib htap_grouped_tests
```

## One billion physical rows

The load created 1,000 tables of 1,000,000 rows, each with an implicit rowid and a single alternating integer. Writers appended to the first partition and updated the generation and sum atomically. A pinned reader checked all partitions for exact row count, contiguous rowids, sum and zero value mismatches. A fresh snapshot checked the appended delta. Integrity checking covered the final database.

| Metric | Result |
|---|---:|
| Initial rows | 1,000,000,000 |
| Final rows | 1,000,010,000 |
| Commits per phase | 5,000 |
| Baseline median / p95 ms | 0.4069005 / 1.891834 |
| Mixed median / p95 ms | 1.311331 / 3.243834 |
| p95 change | +71.5% |
| WAL bytes after mixed writes | 41,364,832 |
| Database bytes after close | 8,024,231,936 |
| Elapsed seconds including load and checks | 1330.89 |

## One million rows with repeated scans

Each run began with a fresh database and 500 baseline commits, followed by 500 commits with all reader snapshots pinned. Readers scanned until the writer finished. Scan volume therefore varies with writer time. Each scan checked count and sum. Readers checked generation and row boundary before and after the writer, then rechecked in a fresh snapshot.

| Readers | Scans | Baseline p95 ms | Mixed p50 ms | Mixed p95 ms | Mixed p99 ms |
|---:|---:|---:|---:|---:|---:|
| 1 | 26 | 13.252 | 1.978 | 10.350 | 14.234 |
| 4 | 195 | 8.604 | 4.887 | 29.646 | 51.309 |
| 16 | 142 | 0.986 | 0.852 | 21.795 | 49.545 |
| 64 | 2210 | 2.187 | 33.085 | 275.684 | 408.219 |

## Fixed work with 64 pinned readers

Four scans per reader and 500 commits per phase. A semaphore controls the number of simultaneous scans. All 64 readers retain snapshots. Trial order reverses in the second pair. Times exclude setup and baseline writes.

| Scan limit | Baseline p95 ms | Mixed p95 ms | Mixed p99 ms | Writer seconds | All work seconds |
|---|---:|---:|---:|---:|---:|
| Unbounded | 8.497 | 41.106 | 132.196 | 4.734 | 5.464 |
| 2 | 6.750 | 7.496 | 16.484 | 0.877 | 15.113 |
| 2 | 1.583 | 1.681 | 7.377 | 0.290 | 13.352 |
| Unbounded | 0.878 | 10.595 | 138.451 | 3.601 | 5.319 |

Limiting active scans reduced mixed writer p95 and p99 in both pairs while increasing total completion time. Two pairs cannot establish an optimal limit. Repeat on dedicated hardware with per-query latency, checkpoint pressure and representative query shapes before selecting a default. The benchmark changes no production policy.

## Native coverage

At commit `1a4677f9c34b0883eda8ed45ee3ca77cb6384d14`, the locked offline debug suite passed 468 tests with zero failures. One test required a separately provisioned native compiler and independently pinned binary and source identities and was ignored. The local checkout matched 179 Git blobs across Rust source, manifests, SQL, schema and fixtures. The grouped-count test runs in memory and checks updates against a direct census, including a late failure. Production rollups remain disabled.

The initial reader sweep ran before the fixed-work option and elapsed-time instrumentation were added. The paired runs used the published driver. The accompanying JSON results give the exact outputs for both experiments and the physical census.
