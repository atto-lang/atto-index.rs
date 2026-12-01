# Proof receipt freshness: reference contract

Keep a claim's recorded solver outcome separate from input freshness and external
authentication. The reference SQLite query in
`formal/proof_receipt_snapshot_model.py` compares a receipt's complete declared
input inventory with a separately supplied, claim-scoped current inventory in one
read snapshot. Changed digests or added input identities are STALE; missing inputs
without a known mismatch are INCOMPLETE; exact nonempty inventories are
MATCHED_INPUTS. Missing receipts and empty receipt inventories are INCOMPLETE.
A known mismatch takes precedence over missing inputs.

An UNSAT label is not itself an authenticated proof. The reference always
returns certified=false, including matching NOT_EXECUTED and UNSAT receipts.
A caller must establish independently which inputs are required, their authentic
digests and solver execution provenance; this model does not prove dependency
completeness. Its synthetic role names are examples, not a production admission
schema. The SQL stores opaque example digests and is not a public ingestion API.

Future compiler-native integration should bind obligation bytes, exact source,
compiler root tree, CFG, solver identity/configuration, assumptions, and dependency
inventory to each immutable receipt. A proof query should expose historical
outcome, freshness, scope, missing or changed input identities, and separate
verification status; a fresh read must not re-use a receipt from another snapshot.
No proof result grants merge authority or runtime-check elimination.

Run both normal and optimized Python. The reference checks 17,496 combinations of
seven input roles, added dependency and four outcomes, plus three real WAL read
observations. This does not execute the production Rust index, MCP or solver.
