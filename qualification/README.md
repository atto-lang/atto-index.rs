# AttoIndex and MCP verification

[Query and MCP verification](../.github/workflows/query-qualification.yml) exercises synthetic workspaces and local binaries on isolated Linux runners. It has no production endpoint. Results depend on build mode, disk, CPU quota and runner load.

## Running the checks

Relevant pull requests use the smoke profile. When the workflow reaches the default branch, the large profile is scheduled for 04:27 UTC daily. Sunday also runs the 100 million reference comparison. Manual dispatch accepts a replay seed, the full comparison, a separate model pilot and an optional p95 ceiling. The default seed in CI is the run ID.

Use Rust and Cargo, Git, Bash, Node 22 or newer, GNU coreutils, a JDK and Z3 on Linux. The model job installs Z3 with apt if missing. Kani installs a pinned verifier and its toolchain. The optional pilot uses npm and downloads model weights. Run these jobs in a disposable checkout with network access for dependencies.

```bash
export ATTO_SEED=314159 ATTO_SCALE=large
bash qualification/record.sh edits
bash qualification/record.sh protocols
bash qualification/record.sh model
bash qualification/record.sh kani
bash qualification/record.sh sqlite
ATTO_FULL=true bash qualification/record.sh sqlite
bash qualification/record.sh pilot
```

The full run creates a database of about 13.4 GB plus build outputs, 100,000 small files and a WAL. The largest stdio cohort starts 128 proxy and 128 index processes together. Use the smoke profile for a smaller run. A full comparison uses a fresh temporary database and resets only the fixture between measurements. All SQL for seeding and resetting is confined to the test.

## What passes

| Suite | What the checks cover |
| --- | --- |
| Edits | Rebuild a clean store after each generated edit. Compare the manifest, scoped reverse and forward diagnostic edges, callers, references and copy lineage. Predict when the generation must advance. Renames, removals, package or namespace moves, repeated edits and empty workspaces are included. |
| Mutation | Keep histories that exercise new combinations of operation, workspace size, occupancy and observed publication result. The large profile runs 512 fresh edits plus 128 mutated histories. The search uses semantic transitions. It does not measure instruction coverage. |
| Publication | Exercise the public refresh API against a separate generation oracle for 4,096 steps in the large profile. Check rollback, stale writes and no-ops. Rebuild and compare reverse queries every 64 steps and at the end. |
| Protocols | Build the pinned [tooling proxy, debugger and Studio client](companions.sh) from public Git revisions. Exercise real stdio sessions, request IDs, readiness, nested framing and calls. Run 4,096 Studio frame cases and compile the Studio client example. The debugger demo target uses loopback. |
| Incident | Follow a synthetic v5 actor recording through the real offline debugger and a compiler map to a pinned statement. Validate source, fact and configuration identities, reject stale pins and check the explicit failing run. Separately compare the typed result with a real proxy over an attached runtime database. |
| Console | Run the existing local console integration suite and verify the advertised tools follow the runtime attachment. The separate browser suite includes the history page. |
| Models | Expect ten unsatisfiable Z3 counterexample searches and four satisfiable controls. The replacement proof assumes correct new rows and a consistent prior reverse map. TLC checks two writers, a pinned reader, two units, two codes and up to three log entries through crash and recovery. |
| Rust logic | Kani checks extracted session admission, generation increments and copy accounting. The harness uses a borrowed error string. Loom checks cancellation with the production control logic using Loom primitives, and a small model of publication and permit release. |

A failed semantic comparison triggers up to 128 reduction attempts that retain its error class. Replay the same commit, profile and seed. Add the reduced array to [the permanent traces](corpus/scopes.json). Each operation holds an action, source slot, destination slot, actor, package and namespace. Actions 0, 1 and 2 delete, move and change scope. Actions 3 and 4 write a unit. Progress in the in-memory mutation pool lasts for one run. The committed regression corpus persists.

Atomic publication is an assumption of the models. These checks leave compiler refinement, complete runtime causality, physical disk durability, all thread schedules and whole-program memory bounds open.

## Performance

Three workloads answer different questions.

- The single-unit test uses one million references, eight readers and 100 commits in the large profile. Every ten-row page must agree with its own snapshot.
- The multi-unit sweep creates real source files for discovery and seeds synthetic compiler rows directly into the regular schema. There are 1,000 references per unit. Separate read-only connections call the typed MCP dispatcher in process while a writer adds hot-key references. Each cohort runs 20 rounds per reader and 20 commits. First-call timings measure fresh connections. The OS page cache may already be warm. Later timings omit each reader's first call. Total page rate includes writer time. The results include WAL size and checkpoint duration.
- The stdio test starts independent direct and proxied sessions against a small fixture. It checks generation and returned error code during real incremental replacements. The large run uses 16, 32, 64 and 128 clients with twelve requests each. These are closed-loop clients and debug builds. Session startup is excluded.

### Same-run comparison

[Public benchmark 53256530021](https://github.com/ORESoftware/atto-index-mirror/actions/runs/53256530021) used 100,000 files and 100 million synthetic references. The default count ran first. The optional index ran second after restoring the hot key and generation on the same runner. Each phase queried 4,800 pages. The second phase may benefit from caching.

| Readers | Baseline read p95 | Indexed read p95 | Baseline pages/s | Indexed pages/s | Baseline commit p95 | Indexed commit p95 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 100.7 ms | 12.3 ms | 194 | 2085 | 4.0 ms | 2.4 ms |
| 32 | 206.5 ms | 26.7 ms | 185 | 1998 | 4.4 ms | 4.4 ms |
| 64 | 442.5 ms | 59.6 ms | 175 | 1852 | 7.5 ms | 9.8 ms |
| 128 | 931.5 ms | 122.0 ms | 164 | 1665 | 3.0 ms | 18.8 ms |

The writer's sample size is small. Repeat on representative workloads before adopting a latency objective. [The optional partial index](../schema/fast_snapshots_v1.sql) speeds up counting rejected units while preserving the empty-store result. Both exact catalogs are supported by this revision. Normal open and migration leave the index off. Older readers can reject a database with the extra index. Upgrade all readers and writers first. Evaluate on a disposable copy. To restore the prior catalog, drop only `ix_units_rejected_v1` on the copy.

```bash
ATTO_FILES=100000 ATTO_COMPARE=1 cargo test --release --locked --test qualification_sweep -- --ignored --nocapture
```

[The large protocol run](https://github.com/ORESoftware/atto-index-mirror/actions/runs/53256976104) measured 779 ms direct and 862 ms proxied p95 at 128 stdio clients. Both exceeded the advisory threshold. The suites verify response consistency independently of latency.

## Incident queries

Start `atto-index serve --mcp --db INDEX --attach runtime=COVERAGE` with a compatible static index and coverage store. The local console advertises the same incident tool for this configuration. To use the proxy, supply the full command and list `atto_index_incident` under the operator's explicit `--servers` configuration. The default proxy allowlist stays unchanged.

Pass exactly `map_id`, `run_id` and `semantic_id`. The map must bind the current static manifest. The run must be complete, loss-free and failed. The declared site must have a recorded hit and a unique matching compiler location. The response provides source and fact digests, observed assertions, static caller candidates and up to sixteen test-run hits on the same map. An observed hit cannot establish actor order or prove why the test failed. The fixture supplies run identity explicitly. The tool never infers a coverage run from an actor name.

## Model pilot

[The paired CPU pilot](https://github.com/ORESoftware/atto-index-mirror/actions/runs/53255885843) used quantized SmolLM2-135M-Instruct on 120 cases across twelve templates and ten synthetic domains. It scored the same four answer choices with raw unit facts and runtime records or a typed tool result. Each arm used the same question, arguments and option order. The model never received the answer label. The scoring script uses only the single next-token logits for the four letters.

| Context | Input tokens | Correct |
| --- | ---: | ---: |
| Selected raw fixture | 94,000 | 26/120 |
| Typed query response | 67,089 | 28/120 |

The indexed context saved 28.6% of prompt tokens. Both results were below the 30 correct expected from uniform guessing. This pilot provides no reliable accuracy advantage. It excludes retrieval planning, tool selection and actual code changes. The deterministic answer checks are separate from model scoring.

## Receipts and history

The workflow retains a JSON receipt and [history.html](history.html) per job for 30 days. Download and extract the artifacts. Open the HTML file locally and select one or more receipt files. The page includes selected prior runs and does no network I/O. Use the [local console](../docs/CONSOLE.md) for live sessions. The paired pilot also emits per-case choices and token counts.

Each receipt records the checked-out revision, job, run, seed, profile, CPU, Rust version, metric groups, outcome and applicable companion pins. A missing measurement group, repeated cohort, tool failure or configured p95 breach fails the job. A p95 above 500 ms creates a warning by default. Set `ATTO_P95_MS` on the runner or `p95_ms` on manual dispatch for a hard ceiling across multi-unit and stdio cohorts. A cancelled runner can stop before it uploads a receipt. The hashes identify tested inputs and do not authenticate their producers.

```bash
node --test qualification/receipt.test.mjs
cd tests/e2e-web
npm ci
npm run install:browsers
node --test --test-concurrency=1 history.e2e.mjs console.e2e.mjs
```
