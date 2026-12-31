# Local runs v1

Record a program you run on this machine, then ask what it logged, how that
differs from the last good run, and which source line printed each message.

```
atto-index run -- COMMAND [ARGS...]
atto-index runs                          # newest first
atto-index runs last-failed              # one run: first error, messages, time by span
atto-index run-diff                      # latest against the last good run of the same command
atto-index run-diff last-failed latest   # did the fix work, without a new error?
atto-index run-function fetch            # did it show up in the logs?
```

A run is named by its ID, `latest`, `last-good` or `last-failed`. MCP clients
and AQL use `atto_index_runs`, `atto_index_run_diff` and
`atto_index_run_function`.

## Recording

The command's output passes through byte for byte, and `atto-index run` exits
with the command's own code (128 plus the signal number if it was killed, 125
if it never started). There is no network listener. Progress is saved every
second, so an interrupted recording keeps what it had.

| Flag | Meaning |
| --- | --- |
| `--root DIR` | Workspace to match against (default: the current directory) |
| `--label TEXT` | A note stored with the run |
| `--run-id ID` | Use an existing ID, for example one shared with a coverage run |
| `--keep-text` | Also store the text of lines that match no statement |
| `--keep-runs N` | Runs to keep (default 50); the last good run of each command is kept too |
| `--max-mb N` | Size limit for the file (default 200); the oldest runs go first |

Each `.atto` file is read when the run starts, so a recording belongs to the
code that ran even if the index is out of date. No index is needed. The command
sees its run ID in `ATTO_RUN_ID`. Other Atto tools do not read it yet.

Plain lines on both streams are read, and so are atto-otel's JSON Lines: logs
and spans in full, metrics as a count.

## Matching

| `match` | Meaning |
| --- | --- |
| `whole` | One statement's text explains the whole line |
| `part` | One statement's text is inside a longer line |
| `unclear` | Several statements fit equally well; they are in `candidates` |
| `location` | No statement fits, but the line names a workspace file and line |
| `none` | Nothing fits |

## What is stored

`.atto/index/runs.sqlite`, readable only by you, separate from the static index
so that rebuilding the index never erases it.

- For a matched line: the text from source with `<*>` in place of values.
- For other lines: a keyed hash of the line without its numbers and quoted
  text, plus a diagnostic code such as `E_PANIC:1` if it has one.
- For settings named in source: the name, and a keyed hash of the value.
- For arguments: flag names and workspace files. Everything else is `<*>`.
- For spans: name, outcome and IDs. Names and outcomes that do not look fixed
  are hashed or stored as `other`.

The key is in `runs.key` beside it. Keep both files out of version control, and
use `--keep-text` only where the program's output is safe to keep.

## Limits

- Standard output and standard error are ordered by arrival, which can differ
  from the order in which they were written.
- `not_seen` means none of the function's log lines appeared. It does not prove
  that the function never ran. `cant_tell` says why.
- An error counts only when the line or its statement states a level.
- A program may format output differently when it is not writing to a terminal.
- A difference between two runs is not by itself the cause of a failure.
- One run keeps up to 10,000 distinct messages and 50,000 spans. `records_dropped`
  counts the rest.
- This is for programs on this machine. It is not production monitoring.
