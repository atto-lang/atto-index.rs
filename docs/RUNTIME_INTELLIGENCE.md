# Runtime diagnostic intelligence v1

Two new typed read-only MCP tools, CLI commands and AQL calls:

- `fault-localization MAP_ID`: ranks runtime sites using Ochiai. Requires the attached runtime map's declared static manifest to equal the current static manifest. Complete loss-free, unsaturated receipts with exactly one receipt per test ID form the cohort (including failures). All duplicates are excluded, not cherry-picked. At least one passing and failing test is needed. Only sites hit by at least one failing test rank. Sort by exact squared-rational score, ties by ordinal. Max 20,000 sites, 10,000 receipts, 100 returned rows, cooperative SQL budget. Mapping uses the existing exact-key bridge; unmapped/ambiguous runtime sites stay explicitly labeled. No inference of causation or missing execution.
- `site-test-evidence MAP_ID SITE_ID [AFTER]`: exact per-run raw counters, outcomes and eligible assertion presence, paginated by run ID. Incomplete, failed, lossy and saturated receipts are visible as raw evidence, not admitted qualification results. No-hit is null, not proof of non-execution.

Both use one read transaction (independent database snapshots), no SQL text from callers, no changes to coverage qualification or guest code. These are not dynamic slices or proof certificates. AQL: `call atto_index_fault_localization` followed by `map_id = "<digest>"`, optional `limit = 30`; analogous `atto_index_site_test_evidence` with `semantic_id` and optional `after`.

Next: explicit test-session inventory, build-matched run comparisons, evidence-enriched static slices and token-budgeted failure context. Counters never establish order or causality.
