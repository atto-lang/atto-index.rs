# Experimental reference count rollup

This is a test-only prototype, not an installed migration or production query
path. The current authoritative query counts the joined fact multiset. The
prototype uses an exact positive count per (kind, target); absence means zero.
Separate kinds preserve identically spelled identities; duplicate facts count
separately. The prototype requires a trusted writer, foreign keys enabled,
validated orphan-free source tables, recursive triggers enabled on **every**
writer connection, and ordinary ABORT conflict semantics. Bootstrap and catalog
admission must be atomic; abort the complete install on any error. SQLite REPLACE
with recursive_triggers=OFF can skip deletion triggers; other conflict policies
can suppress constraint failures. Direct rollup writes, disabled foreign keys,
untrusted schema changes, dropped triggers and unknown writer policies are
unsupported. Until these gates and migration compatibility (#141–144) are
implemented, do not read this rollup as authoritative or install it automatically.

The two-unit SMT model is an abstract integer invariant, not a refinement
proof of SQLite or the Rust store. Rust tests use actual Store DDL but require
native CI. No compiler backend, end-to-end page latency, or billion-row
qualification is implied. Prefer a grouped per-unit publication alternative if
row-trigger write amplification is excessive. Compare snapshot results with
direct authoritative counts under the same read transaction.

Local synthetic SQLite 3.46.1 evidence: 2,187 bounded mutation and rollback
cases; one million physically stored rows; median count scan 32.795 ms versus
0.001983 ms indexed rollup read; bootstrap 0.05357 s; WAL old/new snapshot,
missing-count and overflow rejection, integrity check. REPLACE with recursive
triggers disabled produced a counterexample; enabling them repaired that case.
Not a production benchmark or a general guarantee. 

## Grouped per-unit alternative

The test-only formal/htap_grouped_publication.py reference compares old and
new per-unit multisets in a single IMMEDIATE transaction. Debit previous
contributions, replace the unit, credit the new grouped contributions, then
publish the generation. A no-op or stale writer must not publish a successor.
An exception rolls back the complete transaction. This avoids dependence on
row-trigger conflict-policy behavior; production adoption still requires
all writer entry points, catalog admission, exact fact identity rather than
the reference's simplified projection, bounded memory, and migration tests.
The reference assumes the count table starts consistent and writes are
exclusive to the modeled API; it does not detect arbitrary external corruption.

Locally executed in normal and optimized Python with SQLite 3.46.1:
1,000 three-operation sequences, 3,000 committed/no-op transitions, 1,000
rollback controls, 1,000 stale-generation controls, WAL old/new readers,
and generation exhaustion. No Rust or live compiler execution implied.

## 100-million-row scale reference (2026-12-15)

Synthetic disk-backed SQLite 3.46.1, WAL, synchronous FULL, no concurrent
writer during the scan. Schema: facts(id INTEGER PRIMARY KEY, target INTEGER
NOT NULL, weight INTEGER NOT NULL). Insert exactly 100,000,000 rows, with
id from 1 to 100,000,000, target=id%16 and weight=id%97, in one-million-row
transactions. Five 20M batches took 12.877, 11.024, 11.769, 14.997, 11.679
seconds (sum 62.346s). Main-file bytes after seed: 1,290,063,872.

Query each disjoint 20M primary-key range using SELECT target,count(*),
sum(weight) FROM facts WHERE id>? AND id<=? GROUP BY target ORDER BY target.
All five result sets matched independent residue-class arithmetic oracles;
16 combined groups, count=100000000, weight sum=4799999433. Total SQL scan
time 42.3182s (five separate connections; fixed data, not a cross-snapshot
analytics protocol). No production index schema or representative data
distribution. This establishes physical scale only, not a production SLO.

Materialize the 16 precomputed groups into a count/sum table keyed by target:
2000 point lookups, median 2.224 microseconds, p95 3.005 microseconds.
This excludes scan/bootstrap time. A subsequent one-row writer transaction
inserted id 100000001 and incremented the corresponding count/sum in 1.63ms.
An independently opened WAL reader pinned the old count and maximum id;
after its transaction ended, both reflected the new commit. One-writer
smoke test, not concurrent throughput qualification. No billion-row claim.

formal/htap_grouped_commit.smt2: local libz3 returned six UNSAT safety
queries and two SAT mutant controls. Abstract transition assumes exact
prior aggregate and serialized writers; not a SQL/Rust refinement proof.

## Mixed workload and snapshot identity

The reproducible synthetic WAL benchmark formal/htap_mixed_workload.py
uses 1M narrow physical records, synchronous FULL, 200 baseline commits
and 200 commits while an independent OLAP reader pins its old snapshot.
Each fact insertion, grouped count/sum increment and generation increment
is one transaction. Both normal and optimized Python passed exact group
agreement, old/new snapshot checks and integrity_check on SQLite 3.46.1.
Observed baseline/mixed p95 (ms): normal 2.109/2.074, optimized 1.674/2.106;
WAL at end of pinned writer batch 2,472,032 bytes each. Measurements are
environment-specific, not pass/fail SLOs or a representative production workload.
The reader stays pinned while the writer batch executes; this is not sustained
multi-reader throughput qualification.

The snapshot fence SMT reference assumes one trusted committed state per
(incarnation, generation) and atomic fact/summary publication. Three UNSAT
checks and two SAT negative controls demonstrate why generation alone or
incarnation alone cannot identify a summary. This is an abstract admission
model, not proof that the production database meets those assumptions.
Coordinate incarnation admission with #184 and schema/generation #138–145.

Added native test exercising the test-only trigger prototype through real
replace_unit, apply_refresh and remove_units, including stale generation and
failure at the final generation update. Historical Rust/Java input fixtures
are not live producer executions. Native test is authored, not executed.
No production summary migration or query behavior changed.
