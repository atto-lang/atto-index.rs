# Operational questions v1

Forty questions that SREs and coding agents ask about a codebase, in rank order,
and what the index can say about each one. The catalog lives in
`src/questions.rs`; a test keeps this page in step with it.

```
atto-index questions [sre|llm]
atto-index answer swallowed-errors [FILE|DIR|FUNCTION] [--max N]
atto-index which-log "fetch failed for https://a.example"
```

MCP clients and AQL use the same three calls: `atto_index_questions`,
`atto_index_answer` and `atto_index_match_log`.

## Reading an answer

| Field | Meaning |
| --- | --- |
| `status` | `answered`, `partial` (see `limits`), or `not_in_source` |
| `basis` | `source_tokens`, `compiler_facts` or `both` |
| `finding` | `found`, `none_found`, or `unknown` when nothing was found but some files could not be read |
| `complete_coverage` | Whether every file the answer depends on was read |
| `result.scope` | `matched_by_name` when the compiler rejected the file and calls were matched by name |

`none_found` means no match for the pattern described in `limits`. It is not a
proof that the problem does not exist.

## The questions

| # | Id | Question | For | Status | Basis | Limits |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `which-log` | Which line of code produced this log or error message? | both | answered | source_tokens | Messages built in another function and passed in as a value have no text to match. |
| 2 | `callers` | Who calls this, and under what conditions? | both | answered | compiler_facts | For files the compiler rejected, calls are matched by name and marked as such. |
| 3 | `impact` | What could break if I change this? | both | answered | compiler_facts | Structural candidates. For files the compiler rejected, only callers matched by name. |
| 4 | `errors-raised` | What errors can this raise, including from what it calls? | both | partial | both | Follows compiler-resolved calls four levels deep. Does not subtract errors that are caught on the way. |
| 5 | `swallowed-errors` | Where are errors caught and then ignored, or only logged? | both | answered | source_tokens | `handles_silently` handlers may recover correctly; read them before calling them bugs. |
| 6 | `definition` | Where is this defined and what is its shape? | LLM | answered | compiler_facts | For files the compiler rejected, gives the location only. |
| 7 | `dependencies` | What outside services, databases, queues and files does this use? | both | partial | source_tokens | Recognises standard-library style calls such as http.get; a wrapper with another name is listed only where it makes the underlying call. |
| 8 | `missing-timeouts` | Which network, database or queue calls have no visible timeout? | SRE | partial | source_tokens | Looks for a timeout or deadline call in the same function. A default set in the client or by a caller is not seen. |
| 9 | `retries` | Where do we retry, and is each retry bounded with a wait between attempts? | SRE | partial | source_tokens | Finds retry-named calls and loops that count attempts. For a call, the bound and wait are inside the callee. |
| 10 | `entry-points` | What are the entry points: programs, routes and listening ports? | both | partial | source_tokens | Routes are found when the path is a literal starting with `/`. |
| 11 | `crash-sites` | What can crash the process? | SRE | answered | source_tokens | Lists unwrap, expect, panic, assert, unreachable and todo. Arithmetic, bounds and memory traps are not included. |
| 12 | `callees` | What does this call, step by step? | LLM | answered | compiler_facts | For files the compiler rejected, calls are matched by name. |
| 13 | `effects` | What side effects does this have, directly or through its callees? | both | answered | compiler_facts | Unknown callees are reported as unknown. Needs a file the compiler accepts. |
| 14 | `who-catches` | Who handles an error raised by this? | both | partial | both | Finds direct calls made inside a try block with a handler, not handlers further up the call chain. |
| 15 | `logs` | What does this code log, and at what level? | both | answered | source_tokens | `stdio` output is included and may be ordinary program output. Level is null when the code does not state one. |
| 16 | `logs-on-path` | Which log lines should I expect to see when this runs? | both | partial | both | Follows compiler-resolved calls four levels deep; which ones appear depends on the branches taken. |
| 17 | `config` | What environment variables and settings does it read, and which have no default? | both | partial | source_tokens | A default applied on a later line is not seen, so `has_default` 0 means none next to the read. |
| 18 | `unlogged-errors` | Which errors are raised by functions that log nothing? | SRE | partial | source_tokens | A caller may log the error. Use errors-raised and who-catches to follow one. |
| 19 | `uninstrumented` | Which functions do outside work with no log, span or metric? | SRE | partial | source_tokens | Instrumentation added by a caller or a wrapper is not seen. |
| 20 | `sensitive-logs` | Could any log line expose passwords, tokens or keys? | both | partial | source_tokens | Judged by identifier name; a secret held in a neutrally named variable is missed. |
| 21 | `spans` | What trace spans exist, and are any never finished? | SRE | partial | source_tokens | `finished` 0 means no finish on that name in the same function; the span may be handed to another one. |
| 22 | `metrics` | What metrics are emitted, and which risk high cardinality? | SRE | partial | source_tokens | Cardinality is judged by label name, such as ids, emails and paths. |
| 23 | `contextless-errors` | Which error messages carry no identifying values? | SRE | answered | source_tokens | Counts logs at ERROR or above, raised errors and crash messages. |
| 24 | `ambiguous-logs` | Which log messages cannot be traced to one line? | both | answered | source_tokens | Lists text used in more than one place, and messages with no fixed text. |
| 25 | `value-origin` | Where does this value come from? | LLM | answered | compiler_facts | Follows recorded data flow; gaps in partial functions remain. |
| 26 | `references` | Where is this read or modified? | LLM | answered | compiler_facts | Uses in rejected files are missing. |
| 27 | `noisy-logs` | Which log statements sit inside loops and could flood output? | SRE | answered | source_tokens | Does not know how often the loop runs or whether a level check disables it. |
| 28 | `locks` | Where are locks taken, and is slow work done in the same function? | SRE | partial | source_tokens | `outside_calls` counts I/O in the whole function, not only while the lock is held. |
| 29 | `background-work` | What runs concurrently or in the background? | both | answered | source_tokens | For actor message flow, use the actors query. |
| 30 | `endless-loops` | Which loops run forever, and can they stop or yield? | SRE | partial | source_tokens | Finds `while true` style loops. A loop whose condition never changes is not recognised. |
| 31 | `unreleased-resources` | Which opened files or connections are not visibly closed? | SRE | partial | source_tokens | Looks for a close or a defer in the same function; ownership may release it automatically or pass it on. |
| 32 | `fixed-waits` | Where does the code sleep, and is it polling? | SRE | answered | source_tokens | `in_loop` 1 suggests polling. |
| 33 | `hard-coded-endpoints` | Which hosts and addresses are hard-coded? | SRE | answered | source_tokens | Only the scheme and host are stored. Includes documentation-style URLs in strings. |
| 34 | `hard-coded-secrets` | Are any credentials written into the source? | both | partial | source_tokens | Judged by variable name. The value is never stored in this table or returned. |
| 35 | `dead-code` | Which functions does nothing call? | LLM | partial | source_tokens | Matched by name across the workspace. Skips constructors and on_ hooks. Callers outside the workspace, and functions passed as values, are not seen. Confirm before deleting. |
| 36 | `untested` | Which functions are not called by any test file? | LLM | partial | source_tokens | Direct calls only, matched by name, from files under a test directory or named *_test.atto. Coverage maps give stronger evidence when present. |
| 37 | `rationale` | Why was it written this way? | LLM | partial | source_tokens | Returns comments that give a reason or a rule. Reasons that live in commits or reviews are not here. |
| 38 | `unfinished-work` | What is marked unfinished or risky? | both | answered | source_tokens | Finds TODO, FIXME, HACK and XXX comments. |
| 39 | `recent-changes` | What changed recently near this line? | both | not_in_source | git_history | Run `atto-index hist update`, then `atto-index hist suspects PATH:LINE`. |
| 40 | `live-health` | What is failing or slow right now, and who is on call? | SRE | not_in_source | runtime_telemetry | Needs logs, metrics, traces and an ownership list. Use which-log to go from a live message back to code, and `atto-index run` for programs on this machine. |

The order is a judgement, not a measured frequency. It puts questions that
several of these sources agree on first, then questions that shorten an
incident:

- [SWE-QA](https://arxiv.org/html/2509.14635v2): question types in 41,955 GitHub issues
- [LaToza and Myers](https://ecs.wgtn.ac.nz/foswiki/pub/Events/PLATEAU/2010Program/plateau10-latoza-slides.pdf): 371 hard-to-answer questions from 179 developers
- [Yuan et al.](https://www.usenix.org/publications/login/feb15/yuan): 198 failures; 92% of the catastrophic ones came from mishandled non-fatal errors
- [Google SRE launch checklist](https://sre.google/sre-book/launch-checklist/) and [readiness review](https://sre.google/sre-book/evolving-sre-engagement-model/)
- [OWASP logging cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html): data that must stay out of logs

## How it is built

`atto-index-facts-v1` carries no string literals, and a file the compiler
rejects has no facts. So `src/signals.rs` reads tokens from the source text the
index already stores, using the reference compiler's string and comment rules.
It never writes to a fact table.

| Table | Rows |
| --- | --- |
| `op_scans_v1` | One per scanned file: extractor version, test file or not, any problem |
| `op_functions_v1` | Declarations, linked to the compiler's function when there is one |
| `op_sites_v1` | Logs, spans, metrics, raises, handlers, crashes, I/O, config, locks and similar |
| `op_calls_v1` | Calls by written name |

- Rows are replaced in the same transaction as the file's facts, and go when the file does.
- `atto-index update` fills in files indexed before this layer existed, or by an
  older extractor. That does not change the generation. Run it once after upgrading.
- Message templates keep fixed text and replace each value with `<*>`.
- `severity` is the OpenTelemetry [SeverityNumber](https://opentelemetry.io/docs/specs/otel/logs/data-model/): 5 debug, 9 info, 13 warn, 17 error, 21 fatal.
- Credentials found in source are reported by location and length only, and
  user information is removed from URLs. The file's text is still in `units.source`, as before.
