# Code map v1

Search and navigation over every indexed file, including files the compiler
rejected. Extraction is in `src/code_scan.rs`, storage and queries in
`src/code_map.rs`, tables in `schema/code_map_v1.sql`.

| MCP tool (`atto_index_*`) | CLI | Answers |
| --- | --- | --- |
| `search` | `search QUERY [text\|regex\|symbol\|signature]` | Text and regex, symbols by words, functions by type shape |
| `outline` | `outline [PATH]` | Declarations in a file, or a directory's contents |
| `map` | `map [FOCUS]` | Most depended-on declarations, within a token budget |
| `relations` | `relations [RELATION TARGET [forward\|reverse]]` | Two-way relations; run without arguments to list them |
| `locate` | `locate TEXT` | Stack traces, compiler output and JSON findings (`atto-borrow-check --format json`) mapped to code |
| `brief` | `brief TASK` | Where to start on a task, and which task words the code never mentions |
| `about` | `about TARGET [--repo DIR]` | Everything known about one declaration |
| `what_if` | `what-if TARGET CHANGE` | What must or may change |

`basis: "compiler"` is a resolved fact. `basis: "source"` is matched by name
from tokens: a candidate, never written to a fact table. Rows are replaced in
the same transaction as the unit's facts and removed with it. `update` fills in
units indexed earlier; an older database must be opened once by a writer.

`about` reports when a declaration first reached the main branch by reading Git
on demand: the oldest first-parent commit that touches its header, through file
renames, plus the commit that wrote it and what last changed it. The CLI takes
`--repo DIR`; over MCP it needs `serve --root DIR --allow-pr`. Its `signals`
section fills in when the database also holds operational signals.

A name declared in more than six places links across files only through an
import. `relations` refuses a name declared in more than 50 places and asks for
`file.atto:LINE`.

Checked on 31 December 2026 against seven Atto projects, 3,618 files. The scan
found 8,113 of 8,131 declarations that a separate line pattern found: all 986 in
the six projects, and all but 18 in the conformance fixtures, mostly malformed
or forward declarations. In files the compiler accepts it saw all but 1 of 1,403
compiler functions (names the compiler generates aside) and all but 24 of 878
called names. Text and regex
search returned the same line counts as ripgrep on 24 of 24 queries. Queries
took 10 to 31 ms, and `about` with Git 0.1 to 0.9 s.
Whether a name match points at the right declaration was not measured.

The deadlock relation reports cycles to inspect, not proven deadlocks. These
tools are not registered in AQL.

## Files the compiler rejects

A rejected file has no compiler facts. Tools that need facts (`callers`,
`callees`, `impact`, `context`, `effects`, `paths`) then name the file and its
diagnostic instead of saying that nothing matches. `about`, `search`,
`outline` and `locate` still answer, because they read the source.

Calls made in a rejected file are missing from the call graph. `callers` and
`impact` list such files in `rejected_files_calling_this_name`, matched by name.
