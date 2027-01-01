# Races found by `atto test`, tied to source

`atto test --race FILE.atto` runs a compiled program in every order of its
messages, tasks and channel operations that can matter, and writes
`.atto/test/race-report.json`. When the project has an index, `atto test` also
hands the report to this tool. To store a report yourself:

```
atto-index races ingest .atto/test/race-report.json
```

Then ask:

```
atto-index races                       # everything, open races first
atto-index races Account               # one actor
atto-index races Account.balance       # one field
atto-index races src/bank.atto:12      # a line that takes part in a race
atto-index races lost-update           # one class
```

MCP and AQL have the same query as `atto_index_races`. `atto-index about Account`
also shows the actor's races that are not fixed.

## What an answer contains

| Field | Meaning |
| --- | --- |
| `class`, `on`, `message` | the kind of race, the actor or `Actor.field`, and what goes wrong |
| `lines` | the reads and writes of that field in the actor, with file and line |
| `how` | the steps of one run in which it happened |
| `result`, `in_another_order` | how two runs ended that differ only in order |
| `schedule` | pass it to `atto test --race FILE.atto --schedule ...` to see the run again |
| `repeats` | the same schedule gave the same run a second time |
| `state` | see below |
| `latest_tests` | which programs were tested, how many orders, and whether that was all of them |

`state` is one of:

- `open`: the last test that could tell still found it, and the source is the same.
- `source changed, test again`: the file differs from the one that was tested.
- `fixed`: a later `--race` test with the same compiler and input went through
  every order and did not find it. A test that stopped early, used other input or
  only searched inputs (`--fuzz`) never marks a race as fixed.
- `allowed`: the project lists it under `[race] allow`.

## Limits

- No race here does not mean there is none. `latest_tests` says what was tested;
  a program that is not listed was not.
- "Every order" is the claim of `atto test`; this tool stores it and does not
  check it. The report is validated for shape and size, not for truth.
- `lines` comes from the names in the source, not from the compiler.
- The file is `.atto/index/races.sqlite`, beside `static.sqlite` and readable
  only by you. Rebuilding the index does not touch it. Unlike recorded runs, it
  **does** hold values: program input, field values and output that explain a
  race. Do not store a report from a test that used real data.
- At most 20 tests are kept for each program and compiler, and the ones a race refers to.
