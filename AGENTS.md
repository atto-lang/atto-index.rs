# Agent instructions

## Always commit, push, and open a draft PR when work is ready

When work is complete and verified (tests passing, `git diff --check` clean):

1. **Commit** the work in logical, reviewable commits — one concern per commit
   (e.g. hardening, then each feature separately). Do not leave finished work
   uncommitted in the working tree.
2. **Push** the branch to the remote.
3. **Open a draft PR** (`gh pr create --draft`) against the default branch,
   describing what changed, how it was verified, and any residual items.

Do not merge PRs yourself unless explicitly asked. Draft PRs are for review;
the human decides when they are ready to merge.

## Other standing rules

- Work only in this checkout unless explicitly told otherwise. Sibling clone
  directories (e.g. `.reachability`, `.pr153`, `.bitmap154`, `.mainverify`,
  `.change-history`) are read-only references — never modify them.
- No new dependencies without justification; `Cargo.toml`/`Cargo.lock` are
  intentionally minimal (`rusqlite`, `serde_json`, `sha2`).
- Preserve transactional/incrementality invariants and existing tests.
- Never use secrets/tokens in commits. If CI is blocked (no steps, no runner,
  or out of Actions minutes), mirror the tree into a public test repo under
  an org with available minutes and run Actions there instead — see the
  `ORESoftware/atto-index-mirror` precedent.
