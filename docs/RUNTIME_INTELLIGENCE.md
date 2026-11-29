# Runtime diagnostic intelligence v1

Two new typed read-only MCP tools, CLI commands and AQL calls:

- `fault-localization MAP_ID`: ranks runtime sites using Ochiai. Requires the attached runtime map's declared static manifest to equal the current static manifest. Complete loss-free, unsaturated receipts with exactly one receipt per test ID form the cohort (including failures). All duplicates are excluded, not cherry-picked. At least one passing and failing test is needed. Only sites hit by at least one failing test rank. Sort by exact squared-rational score, ties by ordinal. Max 20,000 sites, 10,000 receipts, 100 returned rows, cooperative SQL budget. Mapping uses the existing exact-key bridge; unmapped/ambiguous runtime sites stay explicitly labeled. No inference of causation or missing execution.
- `site-test-evidence MAP_ID SITE_ID [AFTER]`: exact per-run raw counters, outcomes and eligible assertion presence, paginated by run ID. Incomplete, failed, lossy and saturated receipts are visible as raw evidence, not admitted qualification results. No-hit is null, not proof of non-execution.

Both use one read transaction (independent database snapshots), no SQL text from callers, no changes to coverage qualification or guest code. These are not dynamic slices or proof certificates. AQL: `call atto_index_fault_localization` followed by `map_id = "<digest>"`, optional `limit = 30`; analogous `atto_index_site_test_evidence` with `semantic_id` and optional `after`.

Next: explicit test-session inventory, build-matched run comparisons, evidence-enriched static slices and token-budgeted failure context. Counters never establish order or causality.

## Compare selected runs

`compare-runs MAP_ID LEFT_RUN RIGHT_RUN [AFTER]`, or `call atto_index_compare_runs` with map_id, left_run, right_run, optional after and limit. Both receipts must belong to the same exact map, complete, loss-free and unsaturated; selected run IDs are explicit even if the test IDs repeat. Report left-only hits, right-only hits and count changes, with exact static mapping labels and ordinal pagination. No claim of first divergence, actual order or causality. SQL diagnostic ranking was independently executed over 4,096 synthetic cohort inventories and 104,976 exact rational score comparisons; those checks are not Rust integration execution.

Per-site evidence also includes exact-key static mapping, whole-run saturation and duplicate-test flags, explicit diagnostic-cohort eligibility/exclusion reasons, and up to 32 raw assertion contract IDs per receipt with outcome and existing assertion-view eligibility. A truncated contract list is explicit. Diagnostic cohort membership does not certify an assertion or authorize qualification. Failed receipts can be diagnostic-cohort members. No-hit is still not a proof of non-execution.

## Named contract evidence
`contract-evidence MAP_ID SITE_ID TEST_ID CONTRACT_ID` (MCP/AQL: atto_index_contract_evidence) checks one caller-supplied named obligation, not merely any passing assertion. Missing site, missing receipt, duplicate receipts, incomplete/failed/lossy/saturated execution, contradictory assertions, no recorded hit, hit without the named assertion and declared match are distinct. Bound to declared matching static manifest, exact map/test/site/contract, bounded SQL. No test content or independent contract authenticity established, no test omission or merge eligibility. Finite SQL oracle covers 512 states, 1024 checks; native integration pending.

## Coverage-informed backward slice and seeded failure investigation

`coverage-slice MAP_ID RUN_ID SITE_ID` / `investigate-failure MAP_ID RUN_ID SITE_ID` (typed MCP/AQL equivalents). The seed must be an exact mapped region/error site. Both require a complete loss-free unsaturated exact-map run. Failure mode additionally requires a failed run and recorded seed hit. Each returns the existing line-granular backward static slice, all its returned statements (never filter by hit), and co-located explicit compiler site keys annotated with exact-map/run hits. A missing key or mismatched position/kind remains unknown. The annotation is NOT a positional join or dynamic dependency claim. Seed assertion contracts are raw receipts. Limits: depth 1..8, 1..50 slice rows, 32 keys per line, 32 seed assertions, 256 KiB serialized output, cooperative SQLite budget. One read transaction with independently established main/runtime snapshots. The pilot requires a caller-selected seed; automatic cohort ranking, actual causal tracing and token budgeting remain future work.

Exact production annotation SQL blob eb8104a31c2f6e13061cef5bfbb14681674d7134 was exercised locally against SQLite with 1,152 independent join cases (owner acceptance, key, unit, line, column, kind, map, run and hit), and the 33-row truncation sentinel. All passed. The full Rust integration test, including graph slice and MCP/AQL transport, is authored but requires a Rust build; no current-head execution claim.

## Bulk contract inventory review

`contract-inventory REQUEST_JSON` and typed MCP `atto_index_contract_inventory` accept map_id, snapshot_id (from pr snapshot), static_manifest_sha256 and a nonempty obligations array (1..64) of semantic_id/test_id/contract_id. All rows evaluated in one read transaction through the same helper as contract-evidence. Duplicate tuples, stale pins, oversized input/output and SQL budget failure reject the entire request; no partial green result. Sorted tuples make the inventory digest deterministic. Every requested status is returned with summary counts. No independent completeness or authentic execution claim. AQL v0 only accepts scalar arguments; use the typed MCP or CLI file for arrays. Native tests authored; not executed.
