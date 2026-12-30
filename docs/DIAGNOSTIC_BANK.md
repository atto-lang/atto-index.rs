# Diagnostic bank and history

    atto-index diagnostics list
    atto-index diagnostics explain E_MOVED
    atto-index diagnostics explain E_GUARD java
    atto-index diagnostics import history.sqlite < requests.jsonl
    atto-index diagnostics history history.sqlite E_JAVA_GUARD

Import UTF-8 JSONL with one existing agent-diagnostics request per line.
Provide expected identity independently, original source and the declared
compiler report. Existing v1/v2 inspection limits and fail-fast outcomes
apply to each line. One transaction accepts up to 1024 lines and 4 MiB.
A failure rolls back the batch. Use a dedicated database per workspace.

History is append-only, including repeated imports and accepted units.
Queries return the latest 100 matching observations with a truncation flag.
Use canonical codes for filtering. Unknown codes retain the original spelling.
Wrong-backend claims remain visible in unfiltered history. Inspect the source
hash and compiler identity before interpreting a result. Reports are untrusted,
may contain source excerpts in messages and cannot authorize edits or prove
current correctness. The importer does not write semantic facts.

Rebuild src/diagnostics.json using the command in atto-common-source
diagnostics/README.md and update the snapshot digest test after review.
The input commits for this snapshot are

- atto-common-source 9b52719c9b6decfb61dad8f4ea08a3a1b9ffcb05
- atto-source.java 3529f12a1da39540cf844d7b7283d67a8fb7d23f
- atto-source.rs 96eeba52466491947091227958fe5414c9bcdc7c
- atto-source.llvm ca59d66da512c0c5f91fec9d54d6faaa24c70b8d
- atto-source.js cd6b0f36ba2a3cd3dbc9f6f3815c3fea085024ab
- atto-source.hdl f519a19f43e44b82b0d786cb4044a0125606e0d7
- atto-source.net 4a685a2d29b9e40089b231e5103a174287a12957
- atto-source.cranelift 9ac81551523fe31b2bc2a1469409501fc9b9c5c8
- atto-source.forge 0d1b9fdc52fe064f7c6ca402ce5ff98b6829446e

Backend aliases require exact owner keys (see the pinned manifests above). The bank records
diagnostic metadata only. It cannot infer compiler support or parity.

## Opt-in multi-diagnostic reports

Both audit and the history importer accept atto-compiler-diagnostics-v3. Keep the
v2 fields and provenance rules. Use at most 128 items and pair E_, W_,
N_, H_ and ICE_ with error, warning, note, hint and internal_error
respectively. The outcome must be rejected exactly when an error or
internal error is present. An accepted report may carry warnings.
Fix arrays must remain empty. The agent-diagnostics command still
requires v1 or v2.

The catalog_entries array aligns with diagnostics by position. Filtering
by any canonical code returns the whole report once, retaining duplicates
in original order. Existing history remains readable before and after the
first v3 import. Older clients cannot reliably query multi-code history.

## Catalog audit and backend filtering

    atto-index diagnostics audit < requests.jsonl
    atto-index diagnostics history history.sqlite --backend wasm
    atto-index diagnostics history history.sqlite E_RS_UNBOUND --backend wasm

Audit validates the same requests as import in a temporary in-memory
transaction. It fails on unknown codes, wrong owners, mismatched severities
or a batch with no emitted diagnostics. Supply negative controls in CI.
A passing audit says nothing about producer authenticity or completeness.
Import continues to preserve unregistered emissions for investigation.

Reports declaring compiler atto-source.rs and backend wasm resolve aliases
against the rs extension catalog. The backend filter still selects wasm.
Earlier history retains the resolution recorded at import time.

Include llvm=../atto-source.llvm/diagnostics/extensions.json alongside the
Java and Rust inputs when rebuilding. The LLVM repository's Wasm frontend
example declares backend llvm and selects wasm32-browser or wasm32-isolated
as its target. E_UNBOUND resolves to E_LLVM_UNBOUND there and E_RS_UNBOUND
for atto-source.rs. Use the canonical code when querying history.

## Editor and MCP lookup

Call atto_index_diagnostic_explain with {"code":"E_UNIT_RANGE","owner":"hdl"}.
The response includes the reported spelling, status and matching definition.
The optional owner names the compiler catalog, independent of the target.
Omit it for canonical codes. This lookup requires no workspace database.
Use the CLI for history and audit. Literal inventories can include references
in tests or comments and cannot establish executable compiler support.

Rebuild with the pinned sibling checkouts from the atto-index.rs root.

    python3 ../atto-common-source/diagnostics/build.py out \
      java=../atto-source.java/diagnostics/extensions.json \
      rs=../atto-source.rs/diagnostics/extensions.json \
      llvm=../atto-source.llvm/diagnostics/extensions.json \
      js=../atto-source.js/diagnostics/extensions.json \
      hdl=../atto-source.hdl/diagnostics/extensions.json \
      net=../atto-source.net/diagnostics/extensions.json \
      cranelift=../atto-source.cranelift/diagnostics/extensions.json \
      forge=../atto-source.forge/diagnostics/extensions.json
    cmp out/diagnostics.json src/diagnostics.json

## Source-bound editor previews

    atto-index diagnostics editor < request.json

The MCP tool atto_index_diagnostic_editor accepts the same individual
request object (expected, source, report) as the CLI. Use v1, v2 or v3.
The editor checks the original source digest and the independent expected
identity. The client must check the current buffer digest before display.
The result retains diagnostic order. A null location means unknown. Ranges
use zero-based UTF-16 line positions with exclusive ends. Byte offsets
refer to the original UTF-8 bytes including CRLF.

A reported point has zero width. A matched_text range marks an exact
spelling at that point. Only simple line-leading val mut declarations
and missing spaces after throw!, raise! or panic! before ASCII names
receive advisory replacement previews. These are textual heuristics.
They do not prove token context or semantic correctness. Require user
review and recompile the candidate. The server never writes edits or
accepts compiler-supplied fixes.

## Opt-in MCP history

    ATTO_INDEX_DIAGNOSTIC_HISTORY=/absolute/path/history.sqlite atto-index serve --mcp --db facts.sqlite

Use a trusted operator-selected history database for the workspace.
Only enable this for clients authorized to see unit names and digests.
The server opens the database read-only at startup. Without this setting
the history tool is absent. Clients cannot pass a database path.

Call atto_index_diagnostic_history with {"code":"E_RS_UNBOUND","backend":"wasm"}.
The backend filter is optional. The newest 25 matching reports expose
sequence, logical unit, backend and source digest. Check truncated before
inferring completeness. This is historical metadata with no freshness
guarantee. Use the CLI for full inspections.

Run tests/diagnostic_editor.py with the built index binary, JS reporter
script, JS commit, Rust attoc binary and Rust commit in that order.

## V4 source spans

Audit, import and editor accept atto-compiler-diagnostics-v4. Keep the
v3 envelope, severity rules, typed fields and 128-item limit. Replace
position and precision on each item with these four required fields.

- phase is lex, parse, resolve, check, lower, codegen, link or driver.
- category is syntax, types, ownership, actors, concurrency, effects,
  permissions, modules, memory, backend, resources or internal.
- primary_span is null or an object containing start_byte and end_byte.
- related is an array of up to eight objects containing role and span.
  Roles are origin, declaration, conflict and use. Each span is required.

Spans are half-open UTF-8 byte offsets into the exact original unit.
Zero-width points are valid. Splitting a Unicode scalar or CRLF is invalid.
Other units and transformed text must not be projected into these offsets.
The editor returns declared spans as zero-based UTF-16 ranges. It never
infers fixes from v4 and does not authenticate a producer or its claims.
The existing agent-diagnostics interface remains v1/v2 only.

Run tests/diagnostics_v4.py with the index executable, the Rust
diagnostics_v4_move example and its compiler revision.
