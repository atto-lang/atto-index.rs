# Semantic Git history and merges (draft proposal)

Status: **design note.** Merge *analysis* already exists in `docs/PR.md`;
history is the missing half. `docs/ACCEPTANCE.md` lists semantic history among
"beyond 1.0" extensions; this note scopes the smallest useful version.

## What exists today

- `atto index pr` compiles merge base, base tip and head tip straight from Git
  objects and reports `textual_conflicts` plus `semantic_conflicts`:
  `both_sides_changed`, `call_to_removed_or_resignatured`,
  `new_caller_of_changed_behavior` — behavioral conflicts "what git can't see".
- Open PRs #27 (reject ambiguous Git histories and environment overrides) and
  #33 (pinned four-revision merge candidate impact) harden that surface.
- Facts are content-addressed under `.atto/index/pr-cache/` by
  `(blob sha, path, compiler version)`, so any revision is comparable without
  touching the worktree.

## Gap: history

Merge candidates compare two tips against a base. Nothing answers questions
over the *history* itself:

1. Which past commits changed the behavior (not just the text) of a function?
2. When did a semantic conflict first become possible between two lines of
   development?
3. Which historical revision introduced a call edge that a later refactor
   orphaned?

## Proposal

Reuse the PR machinery for a `semantic-log` direction:

- Define a per-function behavioral fingerprint: position-free facts plus
  whitespace-normalized span (the fingerprint `PR.md` already computes for
  modified functions).
- `atto index hist <path-or-qname>` walks first-parent history, compiles each
  touched revision from Git objects through the same cache, and reports the
  revisions where the fingerprint changed, with the semantic delta class
  (signature change, call-edge change, guard change, literal-only).
- A literal-only fingerprint change is reported as such and never inflated into
  a behavioral claim.
- Cost control: history depth is bounded and cached; a cold walk over a large
  repository reports progress and resumes, it does not block silently.

## Merge extension

`semantic_conflicts` today is pairwise. With fingerprints available per
revision, a merge can also report *divergence history*: how long each side had
been changing the same function before the merge base. That is advisory context
for a reviewer, labeled as history, not as a conflict class.

## Evidence and next steps

No implementation yet; the PR cache and fingerprint code are the foundation.
First step: replay the existing `pr` fixtures through a two-commit history and
check that `hist` reports exactly the fingerprint-changing revision. No
claim about performance until measured on a real repository history.