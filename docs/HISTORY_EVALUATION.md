# Does `hist suspects` find the commit that introduced a bug?

Measured on 2026-12-31 with `atto-index hist eval`. The labels are in [`eval/history`](../eval/history).

## Result

149 Node.js fixes whose commit message says which earlier commit introduced the problem. Each number is the share of places where the known commit was in the top 1, 5 or 10.

| All 149 fixes | top 1 | top 5 | top 10 |
| --- | --- | --- | --- |
| `hist suspects` | **53.5%** | **68.3%** | **76.5%** |
| Blame, then the commits blamed for the nearest lines | 48.5% | 66.9% | 71.3% |
| `git blame` of that line | 48.5% | 48.5% | 48.5% |
| Latest commits to the file | 36.1% | 60.6% | 68.2% |

| The 75 fixes not used to choose the ranking | top 1 | top 5 | top 10 |
| --- | --- | --- | --- |
| `hist suspects` | **49.2%** | **62.5%** | **69.5%** |
| Blame, then the commits blamed for the nearest lines | 43.4% | 59.9% | 63.3% |
| `git blame` of that line | 43.4% | 43.4% | 43.4% |
| Latest commits to the file | 40.4% | 61.5% | 65.6% |

On those 75 fixes, compared with the nearest-blame list:

- **Top 10:** 6.2 points better (95% interval 2.2 to 10.8; 9 fixes better, 1 worse).
- **Top 1 and top 5:** 5.8 and 2.6 points better, but both intervals include zero (-1.5 to 12.9 and -2.2 to 7.6), so these may be chance.

**The gain over blame is real but modest.** What `suspects` adds beyond rank is reasons, deleted code and conflict resolutions.

Other sets:

- **Reverts** (56 from Node.js, every fourth one): 93.2% top 1, against 81.5% for blame. Reverts are easy, because they change exactly the lines their cause changed, so they are kept out of the numbers above.
- **Atto repositories** (17 fixes from 7 repositories): `suspects` 32% / 41% / 46%, nearest blame 30% / 39% / 44%, latest commits 39% / 40% / 40%. Too few to rank the methods.

## What this changed

The ranking shipped in H0 was **no better than blame**: 46.6% / 66.4% / 67.7% on the same 149 fixes. Three things were wrong:

- A commit that wrote the block containing the line scored less than one with an edit five lines away.
- Only commits with an edge within the radius, or a block around the line, were considered at all.
- How recently a commit changed the file was ignored, except for ties.

`suspects` now fuses three lists by rank: seams by distance, the nearest line or deletion, and recency. The fusion constant is the standard 60 already used in `jev`; it was not fitted.

## What it cannot find

- For **18% of places** the commit that introduced the problem never touched the file. No ranking of that file's history can find it.
- **Co-change is a weak lead for those.** Commits to the five files that most often change with the file had the answer in their top 10 for 11 of 46. So `hist cochange` is a separate query, and `suspects` does not use it.
- **SZZ labels are not stored.** SZZ blames the lines a fix changed. Here that names the right commit for 48.5% of places, so labels made that way would be wrong about as often as right.

## Not measured

- **The function channels** (`same_entity`, `upstream`) and conflict resolutions. Only 4 of the 205 places in the 17 Atto fixes are in `.atto` files; most are Rust, C++, Java and CI configuration. Their place in the ranking is a judgement, not a result.
- **Where a bug is noticed.** The lines a fix changed stand in for it. A stack trace or a failing test can point somewhere else.
- **Other projects.** Node.js up to early 2018 is one project with careful commit messages.

## Method

- **Labels were chosen and committed before anything was measured.** They were read by hand from 418 Node.js commits that mention an earlier commit, and from Atto pull requests that name one. Left out: lint, warning, typo and comment fixes, and anything hedged. Ten of the 159 Node.js labels name a commit that is not in the history before the fix (a cherry-pick, usually) and are reported as rejected.
- **Nothing after the fix is visible.** Each question is asked of the repository as of the fix's parent.
- **Questions** are the places the fix changed in files that already existed, at most 20 per fix. Each fix counts once, however many places it has.
- **A cause on a branch** counts as the merge that landed it.
- **Two halves.** Fixes are split by the last digit of their commit id. The ranking was chosen on one half only. The other half was run three times: with the H0 ranking, with the fused one, and again after deletions were added to the nearest list. That last change came from a failing test about deleted code, not from these numbers.
- **Intervals** are 95% bootstrap intervals over fixes.

## Running it again

```sh
atto-index hist eval eval/history/node.json --repo path/to/node --jobs 4
```

It takes one to five minutes and writes nothing to the repository. `hist labels` drafts a label file for another repository from its commit messages; read it before trusting it. On Node.js it found 91 of the 159 hand-read labels, with the same cause each time.
