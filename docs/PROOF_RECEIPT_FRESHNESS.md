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

## Native storage pilot

`ProofReceiptStore` is an explicit separate host database API, not yet a
production CLI/MCP query or an atomic static-index publisher. It appends a
claim, historical outcome and bounded nonempty input map in one transaction.
The content ID is SHA-256 of compact JSON
["atto-proof-receipt-v1", claim, outcome, sorted [[name,digest],...]].
Duplicate inserts return an error. Inspection checks the stored content ID and
claim in a read transaction, compares an independently supplied current input
map, and reports changed, missing and added names. A bounded reverse lookup
returns historical receipt IDs for a claim/input. Certification is always false.
Do not use the static index file or infer current inputs from the stored receipt.
Local exact-schema Python tests passed normal and optimized modes; Rust tests
are authored, not locally executed. Dedicated CI runs both.
