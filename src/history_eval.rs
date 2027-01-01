//! H3: does `hist suspects` find the commit that introduced a bug?
//!
//! A label pairs a fix with the commits known to have introduced what it
//! fixed. For each one the repository is taken as it was just before the fix,
//! `suspects` is asked about the lines the fix changed, and the rank of the
//! known commit is recorded next to what `git blame` alone would answer.
//! Nothing after the fix is visible to either side.
//!
//! Only the text channels (seams, blame and recency) are measured: they work
//! for any language, and there are not yet enough labelled `.atto` bugs to
//! measure the function channels.
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::history::{self, git_bytes, git_exec, git_text, resolve_commit};
use crate::{err, Result};

pub const SCHEMA: &str = "atto-index/history-eval/v1";
pub const DEFAULT_MAX_QUERIES: usize = 20;
pub const MAX_QUERIES: usize = 1_000;
const MAX_LABELS: usize = 10_000;
const MAX_LABEL_BYTES: u64 = 16 * 1024 * 1024;
const TOP: [usize; 3] = [1, 5, 10];
const RESAMPLES: usize = 2_000;

/// `suspects` first; the rest are baselines.
const METHODS: [&str; 4] = ["suspects", "blame_line", "blame_nearest", "file_recent"];

// -------------------------------------------------------------- labels ----

/// Phrases that say the commit named right after them introduced a problem.
const CUES: &[&str] = &[
    "introduced in",
    "introduced by",
    "introduced with",
    "caused by",
    "broken by",
    "broken in",
    "broken since",
    "regression from",
    "regression in",
    "regression of",
    "regressed in",
    "regressed by",
];
/// Words allowed between a cue and the commit it names.
const FILLERS: &[&str] = &[
    "commit", "commits", "the", "merge", "of", "pr", "pull", "request",
];

fn clean(word: &str) -> &str {
    let w = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '#');
    // A commit or pull request URL counts as what it points at.
    match w.rsplit_once('/') {
        Some((head, last)) if head.ends_with("/commit") || head.ends_with("/pull") => last,
        _ => w,
    }
}

/// An abbreviated or full commit id. Short all-digit words are more likely to
/// be numbers, and short all-letter ones to be words.
fn looks_like_sha(w: &str) -> bool {
    (7..=40).contains(&w.len())
        && w.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && (w.len() == 40
            || (w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_lowercase())))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Named {
    Sha(String),
    Pull(u64),
}

fn named(word: &str) -> Option<Named> {
    let w = clean(word);
    if let Some(n) = w.strip_prefix('#') {
        return n.parse().ok().map(Named::Pull);
    }
    looks_like_sha(w).then(|| Named::Sha(w.to_string()))
}

/// What a commit message says introduced the problem it fixes, and how it
/// says so: `revert`, `fixes_trailer` or `stated`.
fn causes_in(message: &str) -> Option<(&'static str, Vec<Named>)> {
    let mut reverted = Vec::new();
    let mut trailer = Vec::new();
    for line in message.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("This reverts commit ") {
            reverted.extend(rest.split_whitespace().next().and_then(named));
        } else if let Some(rest) = line.strip_prefix("Fixes: ") {
            if let Some(Named::Sha(s)) = rest.split_whitespace().next().and_then(named) {
                // An issue link is not a commit; only a bare id counts.
                trailer.push(Named::Sha(s));
            }
        }
    }
    if !reverted.is_empty() {
        return Some(("revert", reverted));
    }
    if !trailer.is_empty() {
        return Some(("fixes_trailer", trailer));
    }
    let words: Vec<&str> = message.split_whitespace().collect();
    let lower: Vec<String> = words
        .iter()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '#')
                .to_lowercase()
        })
        .collect();
    let mut stated = Vec::new();
    for i in 0..words.len().saturating_sub(2) {
        let pair = format!("{} {}", lower[i], lower[i + 1]);
        if !CUES.contains(&pair.as_str()) {
            continue;
        }
        let mut j = i + 2;
        while j < words.len() && j < i + 6 && FILLERS.contains(&lower[j].as_str()) {
            j += 1;
        }
        stated.extend(words.get(j).copied().and_then(named));
    }
    stated.dedup();
    (!stated.is_empty()).then_some(("stated", stated))
}

/// The pull request a commit landed, from `Merge pull request #N` or a
/// trailing `(#N)`.
fn pull_of(subject: &str) -> Option<u64> {
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        return rest.split(' ').next()?.parse().ok();
    }
    let (_, tail) = subject.trim_end().rsplit_once("(#")?;
    tail.strip_suffix(')')?.parse().ok()
}

/// Labels found in commit messages, newest first. They are only as good as
/// the messages: read them before trusting a measurement.
pub fn labels(repo: &Path, rev: &str, max_commits: usize) -> Result<Value> {
    if max_commits == 0 || max_commits > history::MAX_COMMITS_LIMIT {
        return Err(format!(
            "max commits must be in 1..={}",
            history::MAX_COMMITS_LIMIT
        ));
    }
    let head = resolve_commit(repo, rev)?;
    let count = format!("--max-count={max_commits}");
    let out = git_bytes(
        repo,
        &[
            "log",
            "-z",
            "--no-show-signature",
            "--no-color",
            &count,
            "--format=%H%n%P%n%B",
            &head,
        ],
    )?;
    let text = String::from_utf8_lossy(&out);
    let mut commits = Vec::new();
    let mut pulls: BTreeMap<u64, String> = BTreeMap::new();
    for record in text.split('\0').filter(|r| !r.is_empty()) {
        let mut it = record.splitn(3, '\n');
        let (sha, parents, body) = (
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
        );
        if !crate::pr::valid_oid(sha) {
            return Err("malformed log record".into());
        }
        if let Some(n) = pull_of(body.lines().next().unwrap_or("")) {
            // Newest first, so the last one seen is the original landing.
            pulls.insert(n, sha.to_string());
        }
        commits.push((sha, parents.split_whitespace().count(), body));
    }
    let mut found = Vec::new();
    let mut unresolved = 0usize;
    for (sha, parents, body) in &commits {
        if *parents != 1 {
            continue;
        }
        let Some((source, names)) = causes_in(body) else {
            continue;
        };
        let mut causes = Vec::new();
        for n in names {
            let full = match n {
                Named::Sha(s) => resolve_commit(repo, &s).ok(),
                Named::Pull(n) => pulls.get(&n).cloned(),
            };
            match full {
                Some(f) if f != *sha && !causes.contains(&f) => causes.push(f),
                Some(_) => {}
                None => unresolved += 1,
            }
        }
        if !causes.is_empty() {
            found.push(json!({
                "fix": sha, "causes": causes, "source": source,
                "note": body.lines().next().unwrap_or("").chars().take(100).collect::<String>(),
            }));
        }
    }
    Ok(json!({
        "schema": SCHEMA,
        "query": "hist labels",
        "head": head,
        "commits_read": commits.len(),
        "unresolved_references": unresolved,
        "labels": found,
        "gaps": ["labels come from what commit messages say; read them before relying on a measurement"],
    }))
}

struct Label {
    fix: String,
    causes: Vec<String>,
    source: String,
    note: String,
}

fn read_labels(path: &Path) -> Result<Vec<Label>> {
    let at = |e: &str| format!("{}: {e}", path.display());
    let size = std::fs::metadata(path).map_err(|e| at(&e.to_string()))?;
    if !size.is_file() || size.len() > MAX_LABEL_BYTES {
        return Err(at("not a file, or too large"));
    }
    let v: Value = serde_json::from_slice(&std::fs::read(path).map_err(|e| at(&e.to_string()))?)
        .map_err(|e| at(&e.to_string()))?;
    let list = v["labels"]
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= MAX_LABELS)
        .ok_or_else(|| at("expected {\"labels\": [...]} with at least one label"))?;
    let mut seen = HashSet::new();
    list.iter()
        .enumerate()
        .map(|(i, l)| {
            let id = |v: &Value| {
                v.as_str()
                    .filter(|s| crate::pr::valid_oid(s))
                    .map(str::to_string)
                    .ok_or_else(|| at(&format!("label {i}: expected full commit ids")))
            };
            let fix = id(&l["fix"])?;
            let causes = l["causes"]
                .as_array()
                .filter(|c| !c.is_empty())
                .ok_or_else(|| at(&format!("label {i}: no causes")))?
                .iter()
                .map(id)
                .collect::<Result<Vec<_>>>()?;
            if !seen.insert(fix.clone()) {
                return Err(at(&format!("label {i}: {fix} is labelled twice")));
            }
            Ok(Label {
                fix,
                causes,
                source: l["source"].as_str().unwrap_or("unknown").to_string(),
                note: l["note"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

// ------------------------------------------------------------- replaying ----

pub struct EvalOptions {
    pub repo: PathBuf,
    pub labels: PathBuf,
    pub radius: i64,
    /// First-parent commits before each fix that `suspects` may see.
    pub max_commits: usize,
    /// Changed places asked about per fix.
    pub max_queries: usize,
    pub jobs: usize,
}

/// One fix, replayed: the 1-based rank of the known commit per question and
/// method, None when the method did not list it.
struct Replay {
    label: usize,
    parent: String,
    introducing: Vec<String>,
    outside_window: bool,
    places: usize,
    untouched: usize,
    queries: Vec<(String, i64, [Option<usize>; METHODS.len()])>,
}

/// The oldest first-parent commit containing `cause`: itself, or the merge
/// that brought it in. `chain` is newest first.
fn landed(repo: &Path, chain: &[&str], cause: &str) -> Result<Option<usize>> {
    let contains = |i: usize| -> Result<bool> {
        match git_exec(repo, &[], &["merge-base", "--is-ancestor", cause, chain[i]])?.0 {
            0 => Ok(true),
            1 => Ok(false),
            c => Err(format!("git merge-base failed (exit {c})")),
        }
    };
    if let Some(i) = chain.iter().position(|c| *c == cause) {
        return Ok(Some(i));
    }
    if chain.is_empty() || !contains(0)? {
        return Ok(None);
    }
    let (mut yes, mut no) = (0, chain.len());
    while no - yes > 1 {
        let mid = yes + (no - yes) / 2;
        if contains(mid)? {
            yes = mid;
        } else {
            no = mid;
        }
    }
    Ok(Some(yes))
}

fn rank_of<'a>(list: impl IntoIterator<Item = &'a str>, wanted: &[String]) -> Option<usize> {
    list.into_iter()
        .position(|c| wanted.iter().any(|w| w == c))
        .map(|i| i + 1)
}

/// At most `n` of `items`, evenly spread.
fn spread<T>(items: Vec<T>, n: usize) -> Vec<T> {
    let len = items.len();
    if len <= n {
        return items;
    }
    let keep: HashSet<usize> = (0..n).map(|i| i * len / n).collect();
    items
        .into_iter()
        .enumerate()
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, t)| t)
        .collect()
}

/// Why a label cannot be used, or its replay.
type Outcome = std::result::Result<Replay, &'static str>;
/// Results by label number, filled in by the workers as they finish.
type Done = Mutex<Vec<(usize, Result<Outcome>)>>;

fn replay(o: &EvalOptions, index: usize, label: &Label) -> Result<Outcome> {
    let repo = &o.repo;
    if resolve_commit(repo, &label.fix).is_err() {
        return Ok(Err("fix is not in the repository"));
    }
    let Ok(parent) = resolve_commit(repo, &format!("{}^1", label.fix)) else {
        return Ok(Err("fix has no parent"));
    };
    let chain = git_text(repo, &["rev-list", "--first-parent", &parent])?;
    let chain: Vec<&str> = chain.lines().collect();
    let mut introducing = Vec::new();
    let mut outside = true;
    for cause in &label.causes {
        if resolve_commit(repo, cause).is_err() {
            return Ok(Err("cause is not in the repository"));
        }
        if let Some(i) = landed(repo, &chain, cause)? {
            outside &= i >= o.max_commits;
            if !introducing.iter().any(|c| c == chain[i]) {
                introducing.push(chain[i].to_string());
            }
        }
    }
    if introducing.is_empty() {
        return Ok(Err("cause is not in the history before the fix"));
    }

    // Ask about every place the fix changed, in the file as it was before.
    let patches = history::diff(repo, Some(&parent), &label.fix, false)?;
    let old: Vec<&str> = patches
        .iter()
        .filter(|p| !p.hunks.is_empty())
        .filter_map(|p| p.old_path.as_deref())
        .collect();
    let generated = if old.is_empty() {
        HashSet::new()
    } else {
        history::linguist_generated(repo, &parent, &old)?
    };
    let mut places: Vec<(String, i64)> = Vec::new();
    for p in &patches {
        let Some(path) = p.old_path.as_deref().filter(|p| !generated.contains(*p)) else {
            continue;
        };
        for h in p.hunks.iter().filter(|h| !h.whitespace_only) {
            places.push((path.to_string(), h.old_start.max(1)));
        }
    }
    if places.is_empty() {
        return Ok(Err("fix changes no existing lines"));
    }
    let total = places.len();
    let places = spread(places, o.max_queries);

    let base = chain.get(o.max_commits).copied();
    let eras = history::attribute_eras(repo, &parent, &chain)?;
    let mut queries = Vec::new();
    let mut untouched = 0;
    let mut i = 0;
    while i < places.len() {
        let path = places[i].0.clone();
        let store = history::file_store(repo, &parent, &path, base, &eras)?;
        let blamed = history::blame(repo, &parent, &path, false)?;
        let blamed_w = history::blame(repo, &parent, &path, true)?;
        let recent: Vec<String> = {
            let mut st = store
                .conn()
                .prepare("SELECT sha FROM commits ORDER BY rowid DESC")
                .map_err(err)?;
            let rows = st.query_map([], |r| r.get(0)).map_err(err)?;
            rows.collect::<std::result::Result<_, _>>().map_err(err)?
        };
        let touched = recent.iter().any(|c| introducing.contains(c));
        while let Some((_, line)) = places.get(i).filter(|(p, _)| *p == path) {
            let found = history::rank(
                &store,
                &history::SuspectsQuery {
                    path: path.clone(),
                    line: *line,
                    radius: o.radius,
                    limit: history::MAX_SUSPECTS_LIMIT,
                    since: None,
                },
                None,
                Some(&blamed_w),
            )?;
            let ranked = found["suspects"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["sha"].as_str());
            let near: Vec<&str> = history::nearest_blame(&blamed, *line)
                .into_iter()
                .map(|(c, _)| c)
                .collect();
            queries.push((
                path.clone(),
                *line,
                [
                    rank_of(ranked, &introducing),
                    rank_of(near.first().copied(), &introducing),
                    rank_of(near.iter().copied(), &introducing),
                    rank_of(recent.iter().map(String::as_str), &introducing),
                ],
            ));
            untouched += usize::from(!touched);
            i += 1;
        }
    }
    Ok(Ok(Replay {
        label: index,
        parent,
        introducing,
        outside_window: outside,
        places: total,
        untouched,
        queries,
    }))
}

// -------------------------------------------------------------- scoring ----

/// Mean over a fix's questions of whether the known commit was in the top
/// `k`, so a fix with many changed places counts once.
fn hit(r: &Replay, method: usize, k: usize) -> f64 {
    let n = r
        .queries
        .iter()
        .filter(|(_, _, ranks)| ranks[method].is_some_and(|x| x <= k))
        .count();
    n as f64 / r.queries.len() as f64
}

fn reciprocal(r: &Replay, method: usize) -> f64 {
    let s: f64 = r
        .queries
        .iter()
        .map(|(_, _, ranks)| ranks[method].map_or(0.0, |x| 1.0 / x as f64))
        .sum();
    s / r.queries.len() as f64
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// 95% percentile bootstrap interval of the mean, over fixes. Seeded, so the
/// same input prints the same numbers.
fn interval(values: &[f64]) -> [f64; 2] {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let n = values.len();
    let mut means: Vec<f64> = (0..RESAMPLES)
        .map(|_| {
            let s: f64 = (0..n).map(|_| values[(next() % n as u64) as usize]).sum();
            s / n as f64
        })
        .collect();
    means.sort_by(f64::total_cmp);
    [
        round(means[RESAMPLES * 25 / 1000]),
        round(means[RESAMPLES * 975 / 1000 - 1]),
    ]
}

fn score(rs: &[&Replay]) -> Value {
    let n = rs.len() as f64;
    let mean = |f: &dyn Fn(&Replay) -> f64| round(rs.iter().map(|r| f(r)).sum::<f64>() / n);
    let mut methods = serde_json::Map::new();
    for (m, name) in METHODS.iter().enumerate() {
        let mut v = json!({"mrr": mean(&|r| reciprocal(r, m))});
        for k in TOP {
            v[format!("top{k}")] = json!(mean(&|r| hit(r, m, k)));
            // Did any one of the fix's places lead to the known commit?
            v[format!("top{k}_best_place")] =
                json!(mean(&|r| f64::from(u8::from(hit(r, m, k) > 0.0))));
        }
        if m > 0 {
            for k in TOP {
                let d: Vec<f64> = rs.iter().map(|r| hit(r, 0, k) - hit(r, m, k)).collect();
                v[format!("suspects_minus_this_top{k}")] = json!({
                    "mean": round(d.iter().sum::<f64>() / n),
                    "ci95": interval(&d),
                    "fixes_better": d.iter().filter(|x| **x > 0.0).count(),
                    "fixes_worse": d.iter().filter(|x| **x < 0.0).count(),
                });
            }
        }
        methods.insert((*name).into(), v);
    }
    json!({
        "fixes": rs.len(),
        "places": rs.iter().map(|r| r.queries.len()).sum::<usize>(),
        // No ranking of commits that touched the file can find these.
        "cause_never_touched_file": mean(&|r| r.untouched as f64 / r.queries.len() as f64),
        "cause_outside_window": rs.iter().filter(|r| r.outside_window).count(),
        "methods": methods,
    })
}

/// Which half a fix belongs to. Weights may be chosen on `tune` only; `test`
/// is for checking the choice.
fn half(fix: &str) -> &'static str {
    match fix.bytes().next_back() {
        Some(b'0'..=b'7') => "tune",
        _ => "test",
    }
}

pub fn evaluate(o: &EvalOptions) -> Result<Value> {
    if !(0..=history::MAX_RADIUS).contains(&o.radius) {
        return Err(format!("radius must be in 0..={}", history::MAX_RADIUS));
    }
    for (name, v, max) in [
        ("max commits", o.max_commits, history::MAX_COMMITS_LIMIT),
        ("max queries", o.max_queries, MAX_QUERIES),
        ("jobs", o.jobs, crate::update::MAX_JOBS),
    ] {
        if v == 0 || v > max {
            return Err(format!("{name} must be in 1..={max}"));
        }
    }
    let labels = read_labels(&o.labels)?;
    let next = AtomicUsize::new(0);
    let done: Done = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..o.jobs.min(labels.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(l) = labels.get(i) else { break };
                let r = replay(o, i, l);
                done.lock().unwrap().push((i, r));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(i, _)| *i);
    let mut used = Vec::new();
    let mut rejected = Vec::new();
    for (i, r) in done {
        let l = &labels[i];
        match r.map_err(|e| format!("{}: {e}", l.fix))? {
            Ok(r) => used.push(r),
            Err(why) => rejected.push(json!({"fix": l.fix, "note": l.note, "reason": why})),
        }
    }
    if used.is_empty() {
        return Err("no label could be replayed in this repository".into());
    }
    let mut groups: BTreeMap<String, Vec<&Replay>> = BTreeMap::new();
    for r in &used {
        let l = &labels[r.label];
        groups.entry(l.source.clone()).or_default().push(r);
        groups
            .entry(format!("{}/{}", l.source, half(&l.fix)))
            .or_default()
            .push(r);
    }
    let fixes: Vec<Value> = used
        .iter()
        .map(|r| {
            let l = &labels[r.label];
            json!({
                "fix": l.fix, "note": l.note, "source": l.source, "half": half(&l.fix),
                "asked_at": r.parent, "introduced_by": r.introducing,
                "outside_window": r.outside_window, "places_changed": r.places,
                "places": r.queries.iter().map(|(p, line, ranks)| {
                    let mut v = json!({"path": p, "line": line});
                    for (m, name) in METHODS.iter().enumerate() {
                        v[*name] = json!(ranks[m]);
                    }
                    v
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "schema": SCHEMA,
        "query": "hist eval",
        "radius": o.radius,
        "max_commits": o.max_commits,
        "max_queries": o.max_queries,
        "labels": labels.len(),
        "replayed": used.len(),
        "rejected": rejected,
        // Kept apart by source: a revert changes exactly the lines its cause
        // changed, so reverts are far easier than other fixes.
        "results": groups.into_iter().map(|(k, rs)| (k, score(&rs))).collect::<serde_json::Map<_, _>>(),
        "fixes": fixes,
        "gaps": [
            "text channels only: recorded resolutions and function facts are not replayed",
            "the lines a fix changed stand in for where a bug is noticed, which can be elsewhere",
        ],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(s: &str) -> Named {
        Named::Sha(s.into())
    }

    #[test]
    fn messages_name_causes_only_when_they_say_so() {
        let cases: &[(&str, Option<(&str, Vec<Named>)>)] = &[
            (
                "Revert \"x\"\n\nThis reverts commit 1234567890abcdef1234567890abcdef12345678.",
                Some((
                    "revert",
                    vec![sha("1234567890abcdef1234567890abcdef12345678")],
                )),
            ),
            (
                "fix x\n\nFixes: 98bb65f641 \"url\"",
                Some(("fixes_trailer", vec![sha("98bb65f641")])),
            ),
            ("fix x\n\nFixes: https://github.com/a/b/issues/11101", None),
            (
                "fix leak\n\nRegression introduced in\ncommit `69fc85d` (\"x\")",
                Some(("stated", vec![sha("69fc85d")])),
            ),
            (
                "fix\n\nbroken by https://github.com/a/b/commit/69fc85d1.",
                Some(("stated", vec![sha("69fc85d1")])),
            ),
            (
                "fix\n\nA regression from #42, and more.",
                Some(("stated", vec![Named::Pull(42)])),
            ),
            ("introduced in version 1234567", None),
            ("introduced in defaced", None),
            ("see 69fc85d for context", None),
            ("introduced in", None),
        ];
        for (m, want) in cases {
            assert_eq!(causes_in(m), *want, "{m}");
        }
    }

    #[test]
    fn pull_numbers_come_from_merges_and_squashes() {
        assert_eq!(pull_of("Merge pull request #12 from a/b"), Some(12));
        assert_eq!(pull_of("fix: x (#7) (#34)"), Some(34));
        assert_eq!(pull_of("fix #34"), None);
    }

    #[test]
    fn nearest_lists_each_commit_once_by_distance() {
        let b: Vec<String> = ["a", "b", "b", "c", "a"].map(String::from).to_vec();
        let nearest = history::nearest_blame;
        assert_eq!(nearest(&b, 3), [("b", 0), ("c", 1), ("a", 2)]);
        assert_eq!(nearest(&b, 1), [("a", 0), ("b", 1), ("c", 3)]);
        assert!(nearest(&[], 1).is_empty());
    }

    #[test]
    fn spread_keeps_order_and_bound() {
        assert_eq!(spread((0..10).collect(), 3), [0, 3, 6]);
        assert_eq!(spread(vec![1, 2], 3), [1, 2]);
    }

    #[test]
    fn interval_is_repeatable_and_contains_the_mean() {
        let v: Vec<f64> = (0..40).map(|i| f64::from(i % 4 == 0)).collect();
        let [lo, hi] = interval(&v);
        assert!(lo < 0.25 && 0.25 < hi, "{lo} {hi}");
        assert_eq!(interval(&v), [lo, hi]);
        assert_eq!(interval(&[1.0; 5]), [1.0, 1.0]);
    }

    /// A path and its lines.
    type File = (String, Vec<String>);

    struct Repo(PathBuf, u64);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Repo {
        fn git(&self, args: &[&str]) -> String {
            let out = std::process::Command::new("git")
                .current_dir(&self.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "merge.conflictStyle=merge",
                ])
                .args(args)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .env("GIT_AUTHOR_DATE", format!("@{} +0000", self.1))
                .env("GIT_COMMITTER_DATE", format!("@{} +0000", self.1))
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        }

        fn commit(&mut self, message: &str) {
            self.1 += 60;
            self.git(&["add", "-A"]);
            self.git(&[
                "commit",
                "-q",
                "--no-verify",
                "--allow-empty",
                "-m",
                message,
            ]);
        }
    }

    /// The whole basis of the evaluation: a store holding one file's history
    /// ranks exactly as the full store does.
    #[test]
    fn a_one_file_store_ranks_like_the_full_store() {
        let root = std::env::temp_dir().join(format!(
            "atto-index-eval-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut r = Repo(root, 1_700_000_000);
        r.git(&["init", "-q", "-b", "main"]);
        let mut seed = 7u64;
        let mut rnd = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % n
        };
        let mut files: Vec<File> = ["a.txt", "b.txt"]
            .iter()
            .map(|f| {
                (
                    (*f).into(),
                    (0..30).map(|i| format!("{f} line {i}")).collect(),
                )
            })
            .collect();
        let save = |r: &Repo, files: &[File]| {
            for (p, l) in files {
                std::fs::write(r.0.join(p), l.join("\n") + "\n").unwrap();
            }
        };
        save(&r, &files);
        r.commit("start");
        for step in 0..36 {
            let branch = step % 9 == 4;
            if branch {
                r.git(&["switch", "-q", "-c", &format!("side{step}")]);
            }
            let f = rnd(2);
            match step {
                10 => {
                    let to = "moved.txt".to_string();
                    r.git(&["mv", &files[f].0, &to]);
                    files[f].0 = to;
                }
                20 => {
                    // Deleted, then created again under the same name.
                    std::fs::remove_file(r.0.join(&files[f].0)).unwrap();
                    r.commit("delete");
                }
                14 | 29 => {
                    let generated = if step == 14 {
                        "*.txt linguist-generated\n"
                    } else {
                        ""
                    };
                    std::fs::write(r.0.join(".gitattributes"), generated).unwrap();
                }
                25 => {
                    for l in files[f].1.iter_mut().take(3) {
                        l.insert_str(0, "  ");
                    }
                }
                _ => {}
            }
            let l = &mut files[f].1;
            for _ in 0..=rnd(2) {
                let at = rnd(l.len());
                match rnd(3) {
                    0 => l.insert(at, format!("new {step} {at}")),
                    1 if l.len() > 12 => {
                        l.remove(at);
                    }
                    _ => l[at] = format!("edit {step} {at}"),
                }
            }
            save(&r, &files);
            r.commit(&format!("step {step}"));
            if branch {
                r.git(&["switch", "-q", "main"]);
                r.git(&[
                    "merge",
                    "-q",
                    "--no-ff",
                    "-m",
                    "merge",
                    &format!("side{step}"),
                ]);
            }
        }
        let head = r.git(&["rev-parse", "HEAD"]);
        let chain = r.git(&["rev-list", "--first-parent", "HEAD"]);
        let chain: Vec<&str> = chain.lines().collect();
        assert!(chain.len() > 30);
        let eras = history::attribute_eras(&r.0, &head, &chain).unwrap();
        assert!(eras.values().any(|e| *e > 0));
        for window in [1_000, 12] {
            let db = r.0.join(format!(".git/full{window}.sqlite"));
            let mut u = history::UpdateOptions::new(&r.0);
            (u.db, u.max_commits, u.max_merges) = (db.clone(), window, 0);
            history::update(&u).unwrap();
            let full = history::HistoryStore::open_readonly(&db).unwrap();
            let mut compared = 0;
            for (path, text) in &files {
                let base = chain.get(window).copied();
                let one = history::file_store(&r.0, &head, path, base, &eras).unwrap();
                let blamed = history::blame(&r.0, &head, path, true).unwrap();
                for line in 1..=text.len() as i64 {
                    let ask = |s: &history::HistoryStore| {
                        let q = history::SuspectsQuery {
                            path: path.clone(),
                            line,
                            radius: 5,
                            limit: history::MAX_SUSPECTS_LIMIT,
                            since: None,
                        };
                        let mut v =
                            history::rank(s, &q, None, Some(&blamed)).unwrap()["suspects"].take();
                        for c in v.as_array_mut().unwrap() {
                            for reason in c["reasons"].as_array_mut().unwrap() {
                                // Row numbers are the one thing that differs.
                                reason["hunk"]["id"].take();
                            }
                        }
                        v
                    };
                    let want = ask(&full);
                    assert_eq!(ask(&one), want, "{path}:{line} window {window}");
                    compared += want.as_array().unwrap().len();
                }
            }
            assert!(compared > 50, "{compared}");
        }
    }
}
