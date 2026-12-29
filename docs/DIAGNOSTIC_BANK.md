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

- atto-common-source 4b0658efd8de078f771a9cfc2c706cfe2a99b49b
- atto-source.java 3529f12a1da39540cf844d7b7283d67a8fb7d23f
- atto-source.rs b0db94e09a2c268bc08add778f77b1082ad137fd

Backend aliases require exact owner keys (java or rs). The bank records
diagnostic metadata only. It cannot infer compiler support or parity.
