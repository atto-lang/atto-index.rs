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
| `locate` | `locate TEXT` | Stack traces and compiler output mapped to code |
| `brief` | `brief TASK` | Where to start on a task, and which task words the code never mentions |
| `what_if` | `what-if TARGET CHANGE` | What must or may change |

`basis: "compiler"` is a resolved fact. `basis: "source"` is matched by name
from tokens: a candidate, never written to a fact table. Rows are replaced in
the same transaction as the unit's facts and removed with it. `update` fills in
units indexed earlier; an older database must be opened once by a writer.

Not verified yet: accuracy and speed on large real projects. The deadlock
relation reports cycles to inspect, not proven deadlocks. These tools are not
registered in AQL.
