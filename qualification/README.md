# AttoIndex and MCP verification

The query-qualification workflow runs a smaller workload on relevant pull requests. Once it lands on the default branch, the daily and manual jobs run the large profile. Replay a failure using the unsigned seed printed in the log and the same commit. Reproduce the three jobs on Linux with Rust, Git, GNU coreutils and Z3 installed.

```bash
export ATTO_SEED=314159 ATTO_SCALE=large
bash qualification/prove.sh
bash qualification/companions.sh
cargo test --release --locked --test qualification_load -- --ignored --nocapture
```

The companion script fetches public revisions into a temporary directory. The index is built from this checkout. Review the pinned revisions in companions.sh before updating them. The debugger workspace generates a transient Cargo.lock if missing. Compiler, runner and unlocked dependency versions can affect results.

## What the checks establish

- The publication test uses a separate map to predict acceptance, rollback, stale writes, unchanged input and the next generation. It checks forward queries on every step and reverse queries against a clean rebuild every 64 steps and at the end.
- The protocol test starts the index, proxy and debugger separately. Only the debugger demo target listens, on ephemeral loopback. The test checks invalid readiness, nested duplicate decoded keys, successful initialization, repeated initialization, ID correlation, ping and read-only calls. The same seed drives each process. The Studio test checks request and response parsing, including escaped Unicode keys. These generated tests use seeded mutations without coverage feedback.
- The large load uses a temporary WAL database, one synthetic unit, 981 bindings, a 20,000-reference hot key and 980 keys with 1,000 references each. Eight closed-loop readers request ten rows at a time. One writer appends to the hot key and advances the generation atomically 100 times. Each result must agree with its own snapshot. Total page rate includes writer time. The load invokes the typed MCP dispatch function in-process. The separate stdio timings mix pings and read-only tool calls on a small fixture. Neither measurement predicts throughput for an arbitrary production corpus.
- The solver checks induction over abstract session phases, publication transitions and copy accounting. The expected stream contains seven unsatisfiable counterexample searches and three satisfiable controls. Those controls exercise deliberately weakened rules. Unknown, timeout or any other result fails verification. Atomic commit and authorized tool selection are model assumptions. The tests separately exercise the Rust implementation. No compiler refinement, filesystem durability or process RSS theorem is claimed.

## Triage

For a failure, record the workflow run, commit, seed, profile, tool and case number. Replay the same profile before reducing the input. Keep the failing case in a regression test. Compare timing distributions on similar hardware with several independent runs before introducing latency thresholds. Do not connect this harness to a live tenant or a production database.
