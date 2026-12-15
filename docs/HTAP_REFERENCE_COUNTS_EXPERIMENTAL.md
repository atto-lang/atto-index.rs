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
