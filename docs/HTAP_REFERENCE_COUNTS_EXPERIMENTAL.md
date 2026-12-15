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
