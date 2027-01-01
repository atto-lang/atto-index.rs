# Experimental AQL v0
This is a deliberately small shared grammar, not the final relational/graph AQL language. UTF-8, case-sensitive tool names, one call per query, one scalar argument per line. Syntax: `call NAME`, then `KEY = JSON_SCALAR` lines. No raw SQL, chained execution, nested calls or arbitrary paths. Only the service's explicit read-only allowlist is supported. Limit 1..100 (default 50), depth 1..8 (default 3), input 8 KiB, text 512 UTF-8 bytes. Duplicate, unknown, missing or ill-typed arguments fail closed. This is a parser/dispatch budget, not a proof of bounded database work or a network security review.

Browser/API/stdio must share this parser and the existing typed services; do not implement separate query semantics in JS. The existing query response and provenance are returned unchanged. Browser HTTP listener, session/auth, cancellation, response-size enforcement before materialization, statement deadlines, and final AQL grammar remain pending. Host only; no guest linkage or instrumentation changes.

MCP tool: `execute_aql` with `{"query":"call ...\nkey = ..." }`. Use the same CLI query string as one shell argument. Neither implementation is a release qualification.

## Service-specific parser contract

Index also admits `atto_index_paths`, `atto_index_related`, `atto_index_slice`, `atto_index_observed_slice`, `atto_index_effects`, `atto_index_questions`, `atto_index_answer`, `atto_index_match_log`, `atto_index_runs`, `atto_index_run_diff`, `atto_index_run_function`, `atto_index_races`, and `atto_index_explain_non_execution`. The independent model checks the explicit typed fields, service scope, required arguments, and limits; runtime-dependent direction/selector validation remains with the service.
The shared grammar is the same, but each repository's reference table intentionally reflects its own service extensions. Text limits count UTF-8 bytes, not Unicode scalar values or UTF-16 code units. The finite JS model is a parser-table oracle, not proof of SQL execution or backend parity.
