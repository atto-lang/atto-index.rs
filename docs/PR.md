# PR-scoped analysis: `atto index pr`

Gives fresh, PR-specific semantic facts to an LLM (or a human) that is reviewing a pull request, resolving its conflicts, or merging it.

```sh
atto index pr --base main --head feature            # any two refs
atto index pr --pr 42 [--remote origin]             # GitHub PR: gh pr view + git fetch pull/42/head
atto index pr --pr 42 --runtime .atto/index/runtime.sqlite   # + changed-code coverage
atto index serve --mcp --root . --allow-pr          # MCP tool `atto_index_pr`
```

It compiles three trees **straight from git objects** (the merge base, the base tip and the head tip), so the worktree is never touched. Facts are cached under `.atto/index/pr-cache/` by `(blob sha, path, compiler name/version/revision, executable SHA-256, closed-source profile)`, so a re-run compiles only blobs it hasn't seen for that compiler identity. Cache hits are checked against the exact source bytes and declared producer identity. New facts must agree with the compiler exit status before atomic publication. Compiler executable changes during analysis and non-conflict Git merge-tree errors abort the report. This does not attest dynamically loaded dependencies, environment or a malicious compiler/cache writer.

| Section | Contents |
| --- | --- |
| `head_changes` / `base_changes` | Functions added, removed or modified since the merge base, and signature changes (same qname, new arity). For each modified function: return type, calls added and removed, guards, lineage added and removed. The fingerprint is the position-free facts plus the whitespace-normalized source span, so literal-only edits count. |
| `impact` | Transitive callers, in the head tree, of every function the PR modified, with call-site conditions |
| `textual_conflicts` | Files reported by `git merge-tree --write-tree`, with the functions each side changed in them |
| `semantic_conflicts` | What git can't see. `both_sides_changed`: the same function changed on both sides. `call_to_removed_or_resignatured`: one side calls what the other removed or re-signatured, so a clean textual merge won't compile. `new_caller_of_changed_behavior`: one side calls a function whose body the other side changed. |
| `coverage` | Uncovered sites of changed head functions. Evidence counts only from maps whose `static_manifest_sha256` equals the head unit's facts digest. Other evidence is listed as `stale_evidence` and never counted. |
| `rejected_head_units` | Units the compiler rejected (their facts are partial) |

Refs are validated (no leading `-`, no `..`, and a restricted character set). `--pr` uses only the local `gh` and git logins, and the tool never reads or passes tokens. Over MCP, the tool exists only when the server runs with `--root` and `--allow-pr`, because it executes `git` and `attoc`. Its only write is the facts cache.
