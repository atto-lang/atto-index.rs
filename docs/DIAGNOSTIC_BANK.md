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

- atto-common-source fed03896a9c8e4d9b926c2d298c8295acd502837
- atto-source.java 3529f12a1da39540cf844d7b7283d67a8fb7d23f
- atto-source.rs 96eeba52466491947091227958fe5414c9bcdc7c
- atto-source.llvm ca59d66da512c0c5f91fec9d54d6faaa24c70b8d

Backend aliases require exact owner keys (java, rs or llvm). The bank records
diagnostic metadata only. It cannot infer compiler support or parity.

## Opt-in multi-diagnostic reports

Only the history importer accepts atto-compiler-diagnostics-v3. Keep the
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
