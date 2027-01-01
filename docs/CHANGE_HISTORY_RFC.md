# Change history, diff boundaries and conflict resolutions (RFC)

**Status: H0 (#212), H1 (#254, see [What H1 implements](#what-h1-implements)), the git-only part of H2 (#252, see [What H2 implements](#what-h2-implements)) and H3 (#255, see [What H3 implements](#what-h3-implements)) are implemented. H4 is a proposal.** [ACCEPTANCE.md](ACCEPTANCE.md) places "semantic history" and "embeddings" beyond 1.0; this RFC describes what they would be, so that 1.0 work does not close doors on them. All tooling proposed here is Rust, under the organization's Rust-first rule.

**Relationship to other work.** This RFC extends [SEMANTIC_HISTORY_V1.md](SEMANTIC_HISTORY_V1.md) (merged in #194), which proposes `atto index hist <path-or-qname>`: walk first-parent history and report the revisions where a function's behavioural fingerprint changed, with a delta class. That note's `hist` is the function-level query here (`hist fn`); this RFC adds line seams, a persistent store, conflict-resolution records and a statistical layer around it, and uses its command name and delta classes. The embedding parts reuse the vector contract and `jev` rank fusion already on main (#206–#208, [VECTORS_JEV.md](VECTORS_JEV.md)) rather than defining a second one, and pick up learned embeddings when the provider work in draft #54 lands.

## Problem

When a defect shows up at `pay.atto:142`, the useful question is "which changes could have introduced this?" Today that means `git blame`, `git log -L` and `git bisect`. These have three gaps:

1. **Blame only sees surviving lines.** A deletion leaves nothing to blame, yet a removed guard or a truncated edit is a common cause of regressions. The edges of an edit (the seams between changed and unchanged code) are where splice mistakes live, and git does not keep them as queryable objects.
2. **Blame is textual.** A regression at line 142 is often introduced upstream: a changed callee, a changed guard, a value that now flows in differently. Blame cannot follow data or control dependence; AttoIndex can (`slice`, `origin`, `callers`).
3. **Conflict resolutions are not recorded.** A merge commit stores the result, not the conflict or the decision taken. After a rebase even the result's relationship to a conflict is gone. Resolutions, and "evil merges" that change code neither parent had, are disproportionately risky and currently invisible.

## What already exists

- `atto-index pr` ([PR.md](PR.md), `src/pr.rs`) produces facts for the merge base, base and head straight from git objects, caches them by (blob, unit path, compiler identity, executable digest), fingerprints each function position-free (signature, return type, calls, guards, lineage), runs `git merge-tree --write-tree`, and reports semantic conflicts git cannot see (`both_sides_changed`, `call_to_removed_or_resignatured`, `new_caller_of_changed_behavior`). Its output is per run and not persisted.
- [SEMANTIC_HISTORY_V1.md](SEMANTIC_HISTORY_V1.md) proposes `hist` over first-parent history with delta classes (signature change, call-edge change, guard change, literal-only) and "divergence history" for merges. Not implemented.
- Main has a `vectors` table in `static.sqlite` (#206–#208): one deterministic hashed-token embedding per function, cascading with its unit, searched by bounded brute-force cosine through `atto-index similar` and the `atto_index_similar` MCP tool. `src/jev.rs` fuses lexical, vector and ontology ranks by fixed-point reciprocal-rank fusion with an opt-in, digest-bound local reranker ([VECTORS_JEV.md](VECTORS_JEV.md)).
- Draft #54 proposes learned-model profiles and an `EmbeddingProvider` abstraction (local by default) with similarity edges that stay `SUGGESTED`. Not merged.
- [PR_SNAPSHOT_V1.md](PR_SNAPSHOT_V1.md) already handles merge-tree conflict stages (1 ancestor, 2 base, 3 head) and the identity rules for refusing to guess.
- Separate SQLite stores are ATTACHed read-only for cross-store queries (`runtime.sqlite` today).
- Function keys `unit::qname/arity`, site keys, and the certainty vocabulary `EXACT` / `MAY` / `UNKNOWN` ([QUERIES.md](QUERIES.md)).

This RFC persists what `pr` computes, for every commit, and adds the pieces `pr` does not have: line seams, anchors that survive later edits, and resolution records.

## Goals and non-goals

Goals:

- Given a location or a function, return a ranked, explained list of commits and merge resolutions that could plausibly have introduced a defect there.
- Record what happened in each merge conflict: which side was kept, what was rewritten, and what changed outside conflict regions.
- Keep every result labelled by the kind of evidence behind it (see [Evidence classes](#evidence-classes)).

Non-goals:

- Proving which commit caused a defect. The output is a candidate list that narrows or orders a bisect, never a verdict.
- Scoring people. Nothing here aggregates by author; associations are between code entities.
- Replacing git. Git remains the source of truth; the history store is a derived, rebuildable cache.

## Store layout

A new append-only database, `.atto/index/history.sqlite`, separate from `static.sqlite`:

- `static.sqlite` describes one snapshot and replaces a unit when it changes. History grows monotonically and is keyed by commit. Different lifecycles belong in different files, as with `runtime.sqlite`.
- Queries that need both ATTACH `history.sqlite` read-only (`--attach history=...`), so `suspects` can join history rows to the current `slice` / `callers` results.
- Deleting `history.sqlite` loses nothing that cannot be rebuilt from git, except resolution records captured at resolution time (see [Rebases](#rebases-squashes-and-rewritten-history)). Those are exported to a portable JSONL so they can be kept or shared.

Schema sketch (names provisional):

```sql
CREATE TABLE commits (
  sha            TEXT PRIMARY KEY,
  patch_id       TEXT,            -- git patch-id --stable; survives rebase
  parents        TEXT NOT NULL,   -- space-separated
  committed_at   INTEGER NOT NULL,
  is_merge       INTEGER NOT NULL,
  pr_number      INTEGER,         -- from squash/merge metadata when known
  facts_state    TEXT NOT NULL    -- 'none' | 'partial' | 'complete'
);

CREATE TABLE hunks (
  id             INTEGER PRIMARY KEY,
  sha            TEXT NOT NULL REFERENCES commits(sha),
  parent_sha     TEXT NOT NULL,   -- which parent this diff is against
  old_path       TEXT, new_path TEXT,
  old_start INTEGER, old_len INTEGER,
  new_start INTEGER, new_len INTEGER,
  kind           TEXT NOT NULL,   -- 'add' | 'delete' | 'modify'
  whitespace_only INTEGER NOT NULL,
  generated      INTEGER NOT NULL
);

-- The edges of each hunk, in the coordinates of the commit that made them.
CREATE TABLE seams (
  id             INTEGER PRIMARY KEY,
  hunk_id        INTEGER NOT NULL REFERENCES hunks(id),
  edge           TEXT NOT NULL,   -- 'above' | 'below' | 'deletion_point'
  line           INTEGER NOT NULL -- last unchanged line above, first below,
                                  -- or the line a deletion collapsed onto
);

-- Seams carried forward to the indexed HEAD.
CREATE TABLE anchors (
  seam_id        INTEGER PRIMARY KEY REFERENCES seams(id),
  head_sha       TEXT NOT NULL,
  path           TEXT,
  line           INTEGER,         -- NULL when lost
  state          TEXT NOT NULL,   -- 'tracked' | 'shifted_by_rename' | 'lost'
  lost_at_sha    TEXT,
  certainty      TEXT NOT NULL    -- EXACT; MAY after a rename or when one HEAD-to-HEAD
                                  -- diff spanned several commits that changed the file
);

-- Which semantic entities a hunk touched, from facts at that commit.
CREATE TABLE hunk_entities (
  hunk_id        INTEGER NOT NULL REFERENCES hunks(id),
  fn_key         TEXT NOT NULL,   -- unit::qname/arity
  site_key       TEXT,            -- call site / guard / binding when known
  aspect         TEXT NOT NULL,   -- delta classes from SEMANTIC_HISTORY_V1: 'signature'
                                  -- | 'call_edge' | 'guard' | 'literal_only', plus 'flow' | 'effect' | 'body'
  certainty      TEXT NOT NULL    -- EXACT | MAY | UNKNOWN
);

CREATE TABLE merges (
  sha            TEXT PRIMARY KEY REFERENCES commits(sha),
  base_sha       TEXT,            -- merge base used for reconstruction
  reconstructed_tree TEXT,        -- merge-tree output tree id
  git_version    TEXT NOT NULL,
  options        TEXT NOT NULL,   -- strategy, rename detection, conflict style
  fidelity       TEXT NOT NULL    -- 'reconstructed' | 'captured' | 'unknown'
);

CREATE TABLE resolution_regions (
  id             INTEGER PRIMARY KEY,
  merge_sha      TEXT NOT NULL REFERENCES merges(sha),
  path           TEXT NOT NULL,
  result_start INTEGER, result_len INTEGER,
  outcome        TEXT NOT NULL,   -- 'ours' | 'theirs' | 'both' | 'base'
                                  -- | 'rewritten' | 'dropped' | 'unknown'
  outside_conflict INTEGER NOT NULL  -- 1 = evil-merge edit
);

-- Semantic conflicts reported by `pr` and whether the merge addressed them.
CREATE TABLE semantic_conflicts (
  merge_sha      TEXT NOT NULL REFERENCES merges(sha),
  kind           TEXT NOT NULL,   -- as reported by pr.rs
  fn_key         TEXT NOT NULL,
  touched_by_resolution INTEGER NOT NULL
);
```

## Recording diff boundaries

For each commit, against each parent (first parent for ordinary commits; every parent for merges):

1. **Hunks.** `git diff --no-ext-diff --no-textconv -U0 -M -C PARENT SHA`, parsed into `hunks`. Mark hunks whose change disappears under `-w` as `whitespace_only`, and paths matched by `.gitattributes linguist-generated` or a configured list as `generated`. Both are kept but ranked down.
2. **Seams.** For a hunk covering new lines `s .. s+n-1`, the seams are line `s-1` (above) and line `s+n` (below). For a pure deletion (`n = 0`) there is one `deletion_point` between the two surviving neighbours. This is the information blame cannot give.
3. **Entities.** When facts exist for both sides of the diff (from the `pr` blob cache), map each hunk onto the functions whose spans overlap it, and use the fingerprint difference to say which aspect changed: a guard, a call added or removed, the signature, a value flow, an effect. Without facts the hunk stays text-only and `commits.facts_state` says so; a missing mapping is a gap, never "touched nothing".

### Keeping anchors valid as code moves

A seam is recorded in the coordinates of the commit that made it. Line 142 at HEAD was some other line then. Two mechanisms keep it findable:

- **Line anchors carried forward.** Each `update` that advances the indexed HEAD from `H0` to `H1` applies one diff, `git diff -M H0 H1`, to every tracked anchor: a line above a hunk stays put, a line below shifts by the hunk's length difference, a line inside a rewritten region becomes `lost` with `lost_at_sha`. One diff per HEAD advance, not one per historical commit. When a full rebuild is needed, an anchor can be mapped directly with `git diff -M C HEAD -- path`; that answer is labelled `MAY` because git's diff heuristics can align lines differently from the commit-by-commit chain.
- **Entity anchors.** `hunk_entities` refers to `fn_key` and site keys, not lines, so it survives reformatting and moves within a file. Renames across files are followed with git's `-M` / `-C` and confirmed by a matching fingerprint; a rename git detects but the fingerprint contradicts is `MAY`.

A lost line anchor whose entity anchor is still valid is still a candidate, ranked by entity relation rather than line distance.

### What H1 implements

`src/history_fn.rs`. It differs from the sketches above in these ways:

- **A separate command.** `hist facts` runs the compiler; `hist update` stays git-only and fast. It takes commits newest first, 200 per run by default, and stores each one as it finishes.
- **Files are compiled inside their commit.** The `pr` blob cache compiles each file alone, which cannot work for a file with imports. `hist facts` writes the commit's `.atto` files to a scratch directory and compiles there. Facts are reused while the file, the compiler and every file the compiler read are the same.
- **Tables.** `fact_units` and `fact_deps` hold function summaries per file content, `fact_commits` the state and gaps of each commit, and `fn_changes` one row per function a commit changed. `fn_changes` replaces `hunk_entities`: a change belongs to a commit and a function, not to one hunk, and site keys are not stored. `commits.facts_state` stays `none` because that table is append-only.
- **Aspects** are `signature`, `guard`, `call_edge`, `effect`, `flow`, then `literal_only` or `body` when no fact differs but the text does, and `formatting` when only whitespace or comments do. Formatting and plain moves get no weight in `suspects`.
- **Rejected files.** The compiler publishes no functions for a file it rejects, so its commits are `partial` with the reason. A different compiler revisits only commits with gaps.
- **Identity.** A function is followed through a file rename git detects, and through an arity change when its name is otherwise unique in the file. A renamed function starts a new history.
- **`upstream`** follows calls three deep in the facts at the indexed HEAD. The backward slice comes from `static.sqlite` and is used only for files whose indexed content is the content at that HEAD. Both describe HEAD, so these reasons are `MAY`.
- **Score.** Text and function-level evidence are ranked apart and then fused as equals (see [Ranking](#ranking)).

Not covered: a change outside every function, such as a constant that a function reads, is not attributed to that function.

## Recording conflict resolutions

### Reconstructing past merges

For a merge commit `M` with parents `P1`, `P2`:

1. Run `git merge-tree --write-tree --no-messages -z P1 P2` (Git >= 2.38, as in PR_SNAPSHOT_V1). Conflicted files in the output tree contain conflict markers; the NUL-delimited stage records give the ancestor, ours and theirs blobs.
2. Diff the reconstructed tree against `M^{tree}`. Inside conflict regions the difference is the resolution. Outside them, any difference is an edit neither parent made (an "evil merge"), recorded with `outside_conflict = 1`.
3. Classify each conflict region by comparing its resolved text with the three stages: equal to ours, equal to theirs, ours and theirs concatenated (either order) → `both`, equal to the ancestor → `base`, empty → `dropped`, anything else → `rewritten`.
4. Join with `pr`-style semantic conflicts for the same pair. A semantic conflict whose function the resolution never touched is stored with `touched_by_resolution = 0`: "merged with an open semantic conflict" is one of the strongest signals the history store can give.
5. Store the "divergence history" SEMANTIC_HISTORY_V1 describes (how long each side had been changing the same function before the merge base) alongside the merge record, as advisory context rather than a conflict class.

Reconstruction is approximate. The original merge may have used a different Git version, strategy, `-X` options, rename limits or merge drivers. The store records what it used (`git_version`, `options`); when the reconstructed tree's conflict-free files do not agree with `M` in ways a resolution cannot explain, `fidelity` is `unknown` and the outcomes are `unknown`, never guessed. Octopus merges are recorded as `unknown`.

### What H2 implements

`src/history_merge.rs`. It differs from the sketch above in these ways:

- **Every reachable two-parent merge is analyzed**, not only first-parent ones. Conflicts are mostly resolved when main is merged into a branch, and first-parent history never shows those commits.
- **Two more outcomes.** `edited` is a change outside every conflict that the automatic merge does not explain. `markers_committed` is a conflict committed with its markers. When a whole file equals one parent although git merged it cleanly to something else, the row is `ours` or `theirs` with `outside_conflict = 1`: the other side's change was discarded.
- **Captures have their own table** (`captures`), because a rebase has no merge commit. The next `hist update` links a capture to its commit: a merge by its parents, a replayed commit by the resolved blobs it introduced.
- **`fidelity = unknown`** covers octopus merges and merges `merge-tree` cannot redo (unrelated histories, a shallow boundary). It does not try to detect that the original merge used other options, so every outcome is `MAY`.
- **Merge drivers.** `merge-tree` would run a configured `merge.*.driver`, so repositories that configure one are not analyzed, and the report says so.
- **No objects are written to the repository**; reconstructed trees go to a scratch object directory.
- **`hist suspects`** has a `resolution` channel: regions are carried from their commit to the indexed HEAD by one diff per commit, for the newest 50 commits with a recorded resolution of that file. Weights are placeholders like the others.

Still open in H2: following up `pr`'s semantic conflicts (needs compiler facts), divergence history, the rerere import, `patch-id` identity, squash candidates from PR refs, and JSONL export of captures. Until that export exists, deleting `history.sqlite` loses captured resolutions.

### Rebases, squashes and rewritten history

After a rebase the conflict is gone from history, so it has to be captured when it happens:

- **At resolution time.** An explicit `atto-index hist record-resolution` reads the unmerged index stages (1/2/3) and the worktree result just before `git add` / `git rebase --continue`, and writes a `captured` merge record. The org's merge tooling (merge train, merge gate) can call it whenever it resolves a conflict; a resolution an agent made is then as queryable as one a person made.
- **From rerere.** With `rerere.enabled`, Git stores each conflict's preimage and postimage under `.git/rr-cache`. An opt-in importer can turn those into `captured` records. They lack the commit they ended up in, so they are linked by matching the postimage text against later commits and labelled `MAY`.
- **Identity across rewrites.** `git patch-id --stable` links a rebased commit to its pre-rebase twin, so its hunks and entity mappings are reused rather than lost. A `post-rewrite` hook can record old → new shas exactly.
- **Squash merges.** When the PR number is known (commit message trailer or `gh`, as `pr --pr` already does), `refs/pull/N/head` may still hold the original commits; their hunks are attached to the squash commit as `MAY` finer-grained candidates.

## Queries

All are typed CLI commands and MCP tools; none expose SQL. Git-reading commands sit behind the same trust opt-in as `--allow-pr`.

| Command | Answers |
| --- | --- |
| `hist suspects LOC [--radius N] [--since REF] [--limit K]` | Ranked commits and resolutions that could have introduced a defect at `LOC` |
| `hist fn FN_KEY` | Every commit that changed a function and its delta class; this is the `hist` of SEMANTIC_HISTORY_V1, answered from the store |
| `hist resolutions [--merge SHA] [--path P] [--outcome rewritten]` | Recorded resolutions, evil-merge edits and open semantic conflicts |
| `hist seams PATH[:A-B]` | Seams currently anchored in a range, with their commits |
| `hist cochange FN_KEY` | Entities that usually change with this one (statistical; see below) |
| `hist similar (SHA \| TEXT)` | Past changes similar to a change or a description (embeddings; see below) |

`suspects` resolves `LOC` to its function and site, then gathers candidates through three channels:

- **Proximity:** a seam anchored within `N` lines of `LOC`, or a commit whose changed region still encloses `LOC` (`inside`), so the commit that wrote a line far from any seam is still listed.
- **Same entity:** a hunk that touched the function or site at `LOC`, with the aspect.
- **Upstream:** a hunk that touched anything in the backward `slice` of `LOC`, or a callee on a path to it. This is the channel blame cannot provide.

Each result explains itself:

```json
{
  "sha": "<commit>",
  "rank": 2,
  "reasons": [
    {"channel": "upstream", "via": "slice", "fn_key": "pay::settle/2",
     "aspect": "guard", "basis": "structural", "certainty": "EXACT"},
    {"channel": "proximity", "distance": 3, "edge": "deletion_point",
     "basis": "derived", "certainty": "MAY"}
  ],
  "merge_resolution": null,
  "gaps": ["no facts for parent <commit> (compiler rejected src/pay.atto)"]
}
```

### Ranking

The ranker fuses ranked lists by reciprocal rank, with the constant `jev` uses (60), so every rank can be explained by its place in each list (`ranks`):

- **text**: seams and resolutions by distance; the nearest line (`git blame -w`) or deletion point; and, among the commits those two found, the latest to change the file;
- **functions**: same entity and upstream, once `hist facts` has run.

Text and functions then count the same, so a change in a called function is not buried under every commit to this file. Without function facts the order is the text list, which is what [HISTORY_EVALUATION.md](HISTORY_EVALUATION.md) measures.

Within the seam and function lists, a weighted sum decides:

- channel: same entity > upstream (by slice depth) > proximity;
- seam distance (closer is higher; `deletion_point` and `below` edges slightly above `above`);
- aspect: guard and signature changes above body-only changes;
- resolution: `rewritten`, `outside_conflict` and unaddressed semantic conflicts boost; `ours` / `theirs` do not;
- `whitespace_only` and `generated` hunks sink.

The function and resolution weights are still unmeasured. A learned ranker may replace any of this only if it beats it on the evaluation set, and its output must still list the reasons it was given.

## Statistical relations and embeddings

The layers above are structural: they say what a commit did. A second layer can say what tends to go with what. It is useful for ranking and discovery, and it is evidence of a different kind, so it is kept separate.

### Evidence classes

Every row a history query returns carries a `basis`:

- `structural`: read directly from git objects or compiler facts (this commit changed this range; this hunk changed this guard).
- `derived`: computed from structural evidence by a stated rule (an anchor carried through diffs; a reconstructed resolution).
- `statistical`: an association learned from history or a model (co-change, fix-inducing likelihood, embedding similarity).

`certainty` keeps its existing meaning. A `statistical` result is never `EXACT`, and statistical scores are reported in their own field, never folded into the certainty of a structural fact. A query asked for structural evidence only (`--basis structural`) must give the same answer whether or not the statistical layer exists.

### Associations that need no embeddings

These are cheap, explainable and should come first:

- **Co-change coupling.** For each pair of functions, support and confidence of "changed in the same commit", ignoring commits over a size cap (mass renames and formatting runs). It answers "when X changes, Y usually changes too", and the reverse is a review hint: a commit that changes X but not Y is worth a look.
- **Fix-inducing labels (SZZ).** For each commit identified as a fix, take the lines it modified or deleted and trace them back to the commits that last introduced them; those are labelled likely fix-inducing. Plain SZZ is noisy around refactorings and moves; position-free fingerprints and entity anchors make a refactoring-aware variant possible, which is a concrete place AttoIndex can do better than text-only tools.
- **Fix identification.** In order of reliability: reverts (the revert names the bad commit), recorded `git bisect` results, commits with `Fixes #N` linked to a bug-labelled issue, then message heuristics. Each label records where it came from.
- **Seam and resolution fragility.** How often lines near earlier seams, or inside `rewritten` resolution regions, are later touched by fixes. Aggregated per entity and per resolution outcome, never per author.

### Embeddings

Embeddings add fuzzy similarity where exact keys fail:

- **Similar past changes.** Embed each commit's hunks together with their structural summary (functions, aspects, fingerprint deltas). Given a new bug's description, a stack trace or a failing test name, `hist similar` returns past fixes and the commits they fixed. This is information-retrieval bug localization, seeded with structure as well as text.
- **Similar conflicts.** Embed each recorded conflict (stages plus outcome). When a new conflict appears, show how similar ones were resolved: a fuzzy, cross-file version of `rerere`. Suggestions only; a resolution is never applied from a match.
- **Functions like this one.** Embeddings built from facts (call neighbourhood, effects, guard shapes) rather than raw text can find functions that changed for similar reasons, even under different names.

This layer reuses the vector contract already on main ([VECTORS_JEV.md](VECTORS_JEV.md), `src/vector.rs`, `src/jev.rs`) instead of inventing one:

- **Embedding function and search.** Use `vector::embed_text`, `encode` / `decode` and `cosine` unchanged, so history vectors and function vectors are produced and compared the same way. Today these are deterministic hashed-token embeddings: a **lexical** signal, not a learned semantic model, and results are described that way. When a learned provider replaces `embed_text` behind the same contract (the model-profile and `EmbeddingProvider` work in draft #54), history vectors are re-embedded with it.
- **Separate table, same column contract.** Main's `vectors` table lives in `static.sqlite`, is keyed by the current function key and cascades when its unit is replaced. History entities must outlive their units, so they cannot go there. `history.sqlite` gets a `hist_vectors` table with the same columns and checks (`dim`, `embedding` BLOB of `dim * 4` bytes, `source_sha256`), plus `entity_kind` (`hunk` | `resolution_region`), the history row id it refers to, and the embedding profile (function name and version, dimension, input template version). Every vector resolves back to a structural row.
- **Input templates.** A hunk's input is its changed text plus function keys, delta classes and seam kinds; a resolution region's is its three stages plus the outcome. Templates are versioned; a template or profile change re-embeds, and vectors from different profiles are never compared.
- **Ranking.** `suspects` feeds each structural channel (proximity, same entity, upstream) and, when asked, the similarity channel into `jev`'s fixed-point reciprocal-rank fusion as separate ranked lists. The output keeps every channel's reasons; a fused rank never replaces them. An opt-in local reranker uses `jev`'s digest-bound judgments, with abstention distinct from a zero score.

Constraints:

- **Local by default.** The current embeddings run locally with no dependencies. Any future model provider follows #54: local inference by default, remote providers only as an explicit per-workspace opt-in, because the organization does not send private source off the machine.
- **Exact search first, within main's bounds.** Main scans at most 100,000 vectors per search. A long history can exceed that, so `hist similar` filters by path, entity or `--since` before scanning, and reports truncation instead of silently searching part of the history. Any larger cap or approximate index needs a measurement first.
- **Embeddings rank; they do not decide.** In `suspects`, similarity can reorder candidates that a structural channel already found, or be listed separately as "also similar". It never introduces a candidate with no structural link unless asked (`--include statistical`).

### Evaluation before claims

No ranking or statistical feature is described as effective until measured. The labelled set comes from history itself: reverts and their reverted commits, recorded bisect results, and issue-linked fixes. For each labelled defect, ask `suspects` at the fixed location as of the parent of the fix and record whether the known introducing commit appears in the top 1, 5 and 10. Report:

- blame-only baseline (the last commit touching the line);
- structural channels only;
- structural plus co-change and SZZ;
- structural plus embeddings.

The statistical layer earns a default-on place only by beating the structural ranker on this measure, and results are published with the executed commands and corpus, not as projections.

### What H3 implements

`src/history_eval.rs` and `src/history_cochange.rs`. Results are in [HISTORY_EVALUATION.md](HISTORY_EVALUATION.md).

- **`hist labels`** drafts labels from commit messages: reverts, `Fixes: <commit>` and phrases such as "introduced in". `#N` is resolved through merge and squash subjects. Issue trackers and `git bisect` logs are not read.
- **`hist eval`** replays each labelled fix as of its parent and compares `suspects` with three baselines. It builds the history of only the files it asks about; a test checks that this ranks exactly as a full store does.
- **The text ranking was replaced** because the first measurement showed the H0 one was no better than blame.
- **`hist cochange`** counts files, or functions with facts, that change in the same commits. It is `statistical` and is not used by `suspects`, because it found few of the causes `suspects` misses.
- **SZZ labels are not stored.** Tracing a fix's lines with blame named the right commit about half the time.

Open: labels in `.atto` code, without which the function channels cannot be measured; a refactoring-aware SZZ; seam and resolution fragility.

## Cost and backfill

- Hunks, seams and anchors need only git and are cheap; a full history backfill is one pass of `git log -p`-equivalent work.
- Entity mapping needs compiler facts for each commit's changed blobs. Reusing the `pr` blob cache means each distinct blob compiles once. For a long history, backfill facts at merge commits and tags first and fill ordinary commits on demand when a query reaches them; until then they are `facts_state = 'none'` and reported as gaps.
- Merge reconstruction runs one `merge-tree` per merge commit.
- Embeddings are computed incrementally per new commit; a model change triggers a background re-embed.

## Security and trust

- Every git invocation follows `pr.rs`: validated refs, no shell, bounded time, hooks, external diff and textconv disabled, and only in trusted workspaces. The MCP surface stays typed, and the git-reading tools require an explicit opt-in, as `--allow-pr` does.
- Resolution capture and rerere import read `.git` internals and are opt-in.
- Exported resolution JSONL and vectors can contain source fragments and are treated like source for sharing purposes.

## Limits

- The output narrows where to look; it does not establish causation.
- Line anchors through heavy rewrites are lost or `MAY`; entity anchors depend on facts being available for the commits involved.
- Merge reconstruction can disagree with the original merge's configuration; those cases are `unknown`.
- Rebase-time resolutions are only known if captured when they happened.
- Statistical associations reflect the repository's past habits, including its mistakes.

## Milestones

| Milestone | Scope | Depends on |
| --- | --- | --- |
| H0 | `history.sqlite`, hunks, seams, carried anchors, `suspects` by proximity, `seams` (implemented, #212) | git only |
| H1 | Entity mapping, `hist fn`, same-entity and upstream (callees and `slice`) channels (implemented) | compiler facts |
| H2 | Merge reconstruction, resolution outcomes, evil-merge edits, `record-resolution` (implemented); semantic-conflict follow-up, patch-id identity (open) | H0 |
| H3 | Fix labels, co-change, the evaluation harness and baseline numbers (implemented); function channels measured on `.atto` labels (open) | H1 |
| H4 | `hist_vectors` for hunks and resolution regions on main's vector contract; `hist similar`; `jev` fusion in `suspects`; measured against H3 | H3 (learned embeddings later, via #54) |

Each milestone ships with tests on synthetic repositories built in the test (as `tests/git_artifact_policy.rs` does) covering renames, deletions, merges with each outcome, evil merges and rebased commits.

## Open questions

- Should anchors be carried along first-parent history only, or along every branch the index has seen?
- Is `history.sqlite` per worktree or shared across worktrees of the same repository (keyed by object id, it could be shared)?
- Which local embedding model, and does its licence allow redistribution with the tool or only download on first use?
- Should captured resolutions be pushed as git notes (`refs/notes/atto-resolutions`) so they travel with the repository instead of living in one machine's store?
