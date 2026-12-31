//! Conflict-resolution records: the git-only part of milestone H2 of
//! `docs/CHANGE_HISTORY_RFC.md`.
//!
//! Git keeps a merge's result, not its conflict or the decision taken. Two
//! ways to recover it:
//!
//! * **Reconstruction.** `hist update` re-runs `git merge-tree` for every
//!   two-parent merge reachable from HEAD (conflicts are mostly resolved when
//!   main is merged *into* a branch, which first-parent history never shows)
//!   and compares that automatic merge with the tree that was committed.
//!   Inside a conflict region the difference is the resolution; anywhere else
//!   it is an edit the automatic merge does not explain.
//! * **Capture.** After a rebase or cherry-pick no commit records that there
//!   was a conflict, so `hist record-resolution` reads the index stages and
//!   the worktree while the operation is still in progress.
//!
//! The original merge may have used other options, so everything here is
//! `basis: derived`, `certainty: MAY`, and what cannot be rebuilt is
//! `unknown`, never guessed. Reconstructed objects go to a scratch object
//! directory, not the repository. Repositories that configure a merge driver
//! are not analyzed, because merge-tree would run it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::history::{self, git_exec, git_text, map_line, FilePatch, HistoryStore, Hunk};
use crate::update::ScratchDir;
use crate::{err, Result};

pub const DEFAULT_MAX_MERGES: usize = 2_000;
pub const DEFAULT_LIMIT: usize = 50;
pub const MAX_LIMIT: usize = 1_000;
const BATCH: usize = 50;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const OPTIONS: &str =
    "ort; conflictStyle=diff3; renames=true; directoryRenames=conflict; renormalize=false";

pub const OUTCOMES: &[&str] = &[
    "ours",
    "theirs",
    "both",
    "base",
    "dropped",
    "rewritten",
    "edited",
    "markers_committed",
    "unknown",
];

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS merges (
  sha                TEXT PRIMARY KEY,
  parents            TEXT NOT NULL,
  committed_at       INTEGER NOT NULL,
  base_sha           TEXT,
  reconstructed_tree TEXT,
  git_version        TEXT NOT NULL,
  options            TEXT NOT NULL,
  fidelity           TEXT NOT NULL CHECK (fidelity IN ('reconstructed', 'unknown')),
  reason             TEXT,
  conflicted_paths   INTEGER NOT NULL,
  CHECK ((fidelity = 'unknown') = (reason IS NOT NULL))
);
CREATE TABLE IF NOT EXISTS captures (
  id               INTEGER PRIMARY KEY,
  operation        TEXT NOT NULL CHECK (operation IN ('merge', 'rebase', 'cherry-pick', 'revert')),
  ours_sha         TEXT NOT NULL,
  theirs_sha       TEXT NOT NULL,
  captured_at      INTEGER NOT NULL,
  commit_sha       TEXT,
  conflicted_paths INTEGER NOT NULL,
  UNIQUE (operation, ours_sha, theirs_sha)
);
CREATE TABLE IF NOT EXISTS resolution_regions (
  id               INTEGER PRIMARY KEY,
  merge_sha        TEXT REFERENCES merges(sha) ON DELETE CASCADE,
  capture_id       INTEGER REFERENCES captures(id) ON DELETE CASCADE,
  path             TEXT NOT NULL,
  scope            TEXT NOT NULL CHECK (scope IN ('region', 'file')),
  result_start     INTEGER,
  result_len       INTEGER,
  conflicts        INTEGER NOT NULL,
  outcome          TEXT NOT NULL CHECK (outcome IN ('ours', 'theirs', 'both', 'base', 'dropped',
                     'rewritten', 'edited', 'markers_committed', 'unknown')),
  outside_conflict INTEGER NOT NULL CHECK (outside_conflict IN (0, 1)),
  result_oid       TEXT,
  CHECK ((merge_sha IS NULL) <> (capture_id IS NULL)),
  CHECK ((result_start IS NULL) = (result_len IS NULL))
);
CREATE INDEX IF NOT EXISTS resolution_regions_merge ON resolution_regions(merge_sha);
CREATE INDEX IF NOT EXISTS resolution_regions_capture ON resolution_regions(capture_id);
CREATE INDEX IF NOT EXISTS resolution_regions_path ON resolution_regions(path);
";

// ------------------------------------------------------ classification ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub scope: &'static str,
    /// First line and length in the committed result; None when the result
    /// has no such lines to point at.
    pub range: Option<(i64, i64)>,
    /// Conflict regions this row covers (0 for edits outside conflicts).
    pub conflicts: i64,
    pub outcome: &'static str,
    pub outside: bool,
    pub result_oid: Option<String>,
}

type Lines<'a> = Vec<&'a [u8]>;

fn split_lines(b: &[u8]) -> Lines<'_> {
    let mut v: Lines<'_> = b.split(|c| *c == b'\n').collect();
    if v.last().is_some_and(|l| l.is_empty()) {
        v.pop();
    }
    v
}

#[derive(Debug)]
struct Region<'a> {
    /// 1-based inclusive lines of the marked-up file, markers included.
    start: i64,
    end: i64,
    ours: Lines<'a>,
    base: Lines<'a>,
    theirs: Lines<'a>,
    /// More than one line could be a separator: the sides are not known.
    ambiguous: bool,
}

/// Length of the marker if `line` is a run of `c` followed by ` label`,
/// optionally `:path` (git appends the path when sides were renamed).
fn labelled(line: &[u8], c: u8, label: &str) -> Option<usize> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let n = line.iter().take_while(|b| **b == c).count();
    let rest = line[n..]
        .strip_prefix(b" ")?
        .strip_prefix(label.as_bytes())?;
    (n > 0 && (rest.is_empty() || rest[0] == b':')).then_some(n)
}

fn run_of(line: &[u8], c: u8, n: usize, bare: bool) -> bool {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    line.len() >= n
        && line[..n].iter().all(|b| *b == c)
        && match line.get(n) {
            None => true,
            Some(b) => !bare && *b == b' ',
        }
}

/// Conflict regions of a diff3-style marked-up file. Only markers carrying
/// our own labels count, so marker-like source text is never mistaken for one.
fn regions<'a>(lines: &Lines<'a>, open: &str, close: &str) -> Vec<Region<'a>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(n) = labelled(lines[i], b'<', open) else {
            i += 1;
            continue;
        };
        let Some(end) = (i + 1..lines.len()).find(|j| labelled(lines[*j], b'>', close) == Some(n))
        else {
            break;
        };
        let bases: Vec<usize> = (i + 1..end)
            .filter(|j| run_of(lines[*j], b'|', n, false))
            .collect();
        let seps: Vec<usize> = (i + 1..end)
            .filter(|j| run_of(lines[*j], b'=', n, true))
            .collect();
        let (start_line, end_line) = (i as i64 + 1, end as i64 + 1);
        out.push(match (bases.as_slice(), seps.as_slice()) {
            ([b], [s]) if b < s => Region {
                start: start_line,
                end: end_line,
                ours: lines[i + 1..*b].to_vec(),
                base: lines[b + 1..*s].to_vec(),
                theirs: lines[s + 1..end].to_vec(),
                ambiguous: false,
            },
            _ => Region {
                start: start_line,
                end: end_line,
                ours: vec![],
                base: vec![],
                theirs: vec![],
                ambiguous: true,
            },
        });
        i = end + 1;
    }
    out
}

fn touches(h: &Hunk, r: &Region<'_>) -> bool {
    if h.old_len == 0 {
        // An insertion sits after `old_start`.
        r.start - 1 <= h.old_start && h.old_start <= r.end
    } else {
        h.old_start <= r.end && h.old_start + h.old_len > r.start
    }
}

/// Classify every conflict region of `auto` (the marked-up automatic merge)
/// and every other edit, given the `-U0` hunks from `auto` to `result`.
fn classify(
    path: &str,
    auto: &[u8],
    result: &[u8],
    hunks: &[Hunk],
    open: &str,
    close: &str,
) -> Vec<Row> {
    let (a, r) = (split_lines(auto), split_lines(result));
    let found = regions(&a, open, close);
    // A resolution can spill over the markers, and one edit can span several
    // regions: grow each region to its hunks, then join what overlaps.
    let mut groups: Vec<(i64, i64, Vec<&Region<'_>>)> = Vec::new();
    for reg in &found {
        let (mut lo, mut hi) = (reg.start, reg.end);
        for h in hunks.iter().filter(|h| h.old_len > 0 && touches(h, reg)) {
            lo = lo.min(h.old_start);
            hi = hi.max(h.old_start + h.old_len - 1);
        }
        match groups.last_mut() {
            Some(g) if lo <= g.1 => {
                g.1 = g.1.max(hi);
                g.2.push(reg);
            }
            _ => groups.push((lo, hi, vec![reg])),
        }
    }
    let mut out = Vec::new();
    for (lo, hi, regs) in &groups {
        let above = map_line(hunks, lo - 1);
        let below = if *hi >= a.len() as i64 {
            Some(r.len() as i64 + 1)
        } else {
            map_line(hunks, hi + 1)
        };
        let range = match (above, below) {
            (Some(x), Some(y)) if y > x && y <= r.len() as i64 + 1 => Some((x + 1, y - x - 1)),
            _ => None,
        };
        let outcome = match range {
            None => "unknown",
            Some((start, len)) => {
                let got = &r[(start - 1) as usize..(start - 1 + len) as usize];
                resolve(&a, *lo, *hi, regs, got, open)
            }
        };
        out.push(Row {
            path: path.into(),
            scope: "region",
            range,
            conflicts: regs.len() as i64,
            outcome,
            outside: false,
            result_oid: None,
        });
    }
    for h in hunks
        .iter()
        .filter(|h| !found.iter().any(|r| touches(h, r)))
    {
        out.push(edited(path, h));
    }
    out
}

fn edited(path: &str, h: &Hunk) -> Row {
    Row {
        path: path.into(),
        scope: "region",
        range: Some((h.new_start, h.new_len)),
        conflicts: 0,
        outcome: "edited",
        outside: true,
        result_oid: None,
    }
}

fn resolve(
    a: &Lines<'_>,
    lo: i64,
    hi: i64,
    regs: &[&Region<'_>],
    got: &[&[u8]],
    open: &str,
) -> &'static str {
    if got.iter().any(|l| labelled(l, b'<', open).is_some()) {
        return "markers_committed";
    }
    if regs.iter().any(|r| r.ambiguous) {
        return "unknown";
    }
    // What lines lo..=hi become when every region is resolved the same way.
    let with = |pick: &dyn Fn(&Region<'_>, &mut Vec<Vec<u8>>)| -> bool {
        let mut want: Vec<Vec<u8>> = Vec::new();
        let mut at = lo;
        for r in regs {
            want.extend((at..r.start).map(|l| a[(l - 1) as usize].to_vec()));
            pick(r, &mut want);
            at = r.end + 1;
        }
        want.extend((at..=hi).map(|l| a[(l - 1) as usize].to_vec()));
        want.len() == got.len() && want.iter().zip(got).all(|(w, g)| w.as_slice() == *g)
    };
    let push = |out: &mut Vec<Vec<u8>>, l: &Lines<'_>| out.extend(l.iter().map(|x| x.to_vec()));
    if with(&|r, o| push(o, &r.ours)) {
        "ours"
    } else if with(&|r, o| push(o, &r.theirs)) {
        "theirs"
    } else if with(&|r, o| {
        push(o, &r.ours);
        push(o, &r.theirs)
    }) || with(&|r, o| {
        push(o, &r.theirs);
        push(o, &r.ours)
    }) {
        "both"
    } else if with(&|_, _| {}) {
        "dropped"
    } else if with(&|r, o| push(o, &r.base)) {
        "base"
    } else {
        "rewritten"
    }
}

/// Outcome of a conflict with no line regions (modify/delete, binary, modes),
/// from the three stage ids and the id in the result.
fn file_outcome(stages: &Stages, result: Option<&str>) -> &'static str {
    let [base, ours, theirs] = stages;
    match result {
        None if ours.is_none() => "ours",
        None if theirs.is_none() => "theirs",
        None => "dropped",
        r if r == ours.as_deref() => "ours",
        r if r == theirs.as_deref() => "theirs",
        r if r == base.as_deref() => "base",
        _ => "rewritten",
    }
}

fn file_row(path: &str, outcome: &'static str, outside: bool, oid: Option<String>) -> Row {
    Row {
        path: path.into(),
        scope: "file",
        range: None,
        conflicts: i64::from(!outside),
        outcome,
        outside,
        result_oid: oid,
    }
}

/// Blob ids at stage 1 (base), 2 (ours) and 3 (theirs).
type Stages = [Option<String>; 3];

/// `mode oid stage\tpath` records, as printed by merge-tree and ls-files.
/// Returns the stages by path and how many paths were not UTF-8.
fn parse_stages<'a>(
    records: impl Iterator<Item = &'a [u8]>,
) -> Result<(BTreeMap<String, Stages>, usize)> {
    let mut out: BTreeMap<String, Stages> = BTreeMap::new();
    let mut skipped = 0;
    for rec in records {
        let tab = rec
            .iter()
            .position(|b| *b == b'\t')
            .ok_or("malformed stage record")?;
        let head = std::str::from_utf8(&rec[..tab]).map_err(|_| "malformed stage record")?;
        let f: Vec<&str> = head.split(' ').collect();
        let (oid, stage) = match f.as_slice() {
            [_, oid, stage] if crate::pr::valid_oid(oid) => (*oid, *stage),
            _ => return Err("malformed stage record".into()),
        };
        let stage = match stage {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            _ => return Err("malformed stage number".into()),
        };
        match std::str::from_utf8(&rec[tab + 1..]) {
            Ok(p) => out.entry(p.into()).or_default()[stage] = Some(oid.into()),
            Err(_) => skipped += 1,
        }
    }
    Ok((out, skipped))
}

// ------------------------------------------------------ reconstruction ----

/// A repository plus a scratch object directory for reconstructed trees.
struct Lab {
    repo: PathBuf,
    env: Vec<(&'static str, OsString)>,
    _scratch: ScratchDir,
}

impl Lab {
    fn new(repo: &Path) -> Result<Lab> {
        let objects = git_text(
            repo,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
        )?;
        let scratch = ScratchDir::new("atto-index-merge")?;
        Ok(Lab {
            repo: repo.into(),
            env: vec![
                ("GIT_OBJECT_DIRECTORY", scratch.path().as_os_str().into()),
                (
                    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                    objects.trim_end_matches(['\r', '\n']).into(),
                ),
            ],
            _scratch: scratch,
        })
    }

    fn run(&self, args: &[&str]) -> Result<(i32, Vec<u8>)> {
        git_exec(&self.repo, &self.env, args)
    }

    fn ok(&self, args: &[&str]) -> Result<Vec<u8>> {
        match self.run(args)? {
            (0, out) => Ok(out),
            (c, _) => Err(format!("git {} failed (exit {c})", args[0])),
        }
    }

    fn blob(&self, spec: &str) -> Result<Vec<u8>> {
        self.ok(&["cat-file", "blob", spec])
    }

    fn tree(&self, tree: &str) -> Result<HashMap<String, String>> {
        let out = self.ok(&["ls-tree", "-r", "-z", "--full-tree", tree])?;
        let mut map = HashMap::new();
        for rec in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let Ok(rec) = std::str::from_utf8(rec) else {
                continue;
            };
            let (head, path) = rec.split_once('\t').ok_or("malformed tree record")?;
            let oid = head.split(' ').nth(2).ok_or("malformed tree record")?;
            map.insert(path.to_string(), oid.to_string());
        }
        Ok(map)
    }
}

/// Merge drivers named in the repository's configuration.
fn configures_merge_driver(repo: &Path) -> Result<bool> {
    match git_exec(
        repo,
        &[],
        &[
            "config",
            "--name-only",
            "--get-regexp",
            r"^merge\..*\.driver$",
        ],
    )? {
        (0, _) => Ok(true),
        (1, _) => Ok(false),
        (c, _) => Err(format!("git config failed (exit {c})")),
    }
}

struct Merge {
    sha: String,
    tree: String,
    parents: Vec<String>,
    committed_at: i64,
}

fn reachable_merges(repo: &Path, head: &str) -> Result<Vec<Merge>> {
    let out = git_text(
        repo,
        &[
            "rev-list",
            "--min-parents=2",
            "--no-commit-header",
            "--format=%H %T %ct %P",
            head,
        ],
    )?;
    out.lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 5 {
                return Err("malformed merge record".into());
            }
            Ok(Merge {
                sha: f[0].into(),
                tree: f[1].into(),
                committed_at: f[2].parse().map_err(|_| "malformed commit timestamp")?,
                parents: f[3..].iter().map(|s| s.to_string()).collect(),
            })
        })
        .collect()
}

struct Analysis {
    base: Option<String>,
    tree: String,
    conflicted: usize,
    rows: Vec<Row>,
}

fn analyze(lab: &Lab, m: &Merge) -> Result<Analysis> {
    let [p1, p2] = m.parents.as_slice() else {
        return Err("octopus merge".into());
    };
    let (code, out) = lab.run(&[
        "-c",
        "merge.conflictStyle=diff3",
        "-c",
        "merge.renames=true",
        "-c",
        "merge.directoryRenames=conflict",
        "-c",
        "merge.renormalize=false",
        "merge-tree",
        "--write-tree",
        "--no-messages",
        "-z",
        p1,
        p2,
    ])?;
    if code != 0 && code != 1 {
        return Err(format!("merge-tree failed (exit {code})"));
    }
    let mut records = out.split(|b| *b == 0).filter(|r| !r.is_empty());
    let auto = records
        .next()
        .and_then(|t| std::str::from_utf8(t).ok())
        .filter(|t| crate::pr::valid_oid(t))
        .ok_or("merge-tree did not return a tree")?
        .to_string();
    let (stages, skipped) = parse_stages(records)?;
    if skipped > 0 {
        return Err("conflicted path is not UTF-8".into());
    }
    if auto == m.tree && stages.is_empty() {
        return Ok(Analysis {
            base: None,
            tree: auto,
            conflicted: 0,
            rows: vec![],
        });
    }
    let base = lab
        .run(&["merge-base", p1, p2])
        .ok()
        .and_then(|(_, o)| String::from_utf8(o).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| crate::pr::valid_oid(s));
    let patches = history::diff_with(&lab.repo, &lab.env, Some(&auto), &m.tree, false, None)?;
    let by_old: HashMap<&str, &FilePatch> = patches
        .iter()
        .filter_map(|p| p.old_path.as_deref().map(|o| (o, p)))
        .collect();
    let (ours, theirs, result) = (lab.tree(p1)?, lab.tree(p2)?, lab.tree(&m.tree)?);
    let mut rows = Vec::new();
    for (path, st) in &stages {
        let patch = by_old.get(path.as_str()).copied();
        let new_path = patch
            .map_or(Some(path.as_str()), |p| p.new_path.as_deref())
            .filter(|p| result.contains_key(*p));
        // Only a content conflict leaves markers in the automatic merge.
        let marked = match (&st[1], &st[2]) {
            (Some(_), Some(_)) => lab.blob(&format!("{auto}:{path}")).ok(),
            _ => None,
        }
        .filter(|b| !regions(&split_lines(b), p1, p2).is_empty());
        let oid = new_path.and_then(|p| result.get(p));
        match (marked, new_path) {
            (Some(a), Some(np)) if patch.is_none_or(|p| !p.binary && !p.unsupported) => {
                let r = lab.blob(&format!("{}:{np}", m.tree))?;
                let hunks = patch.map(|p| p.hunks.as_slice()).unwrap_or(&[]);
                rows.extend(classify(np, &a, &r, hunks, p1, p2));
            }
            _ => rows.push(file_row(
                new_path.unwrap_or(path),
                file_outcome(st, oid.map(String::as_str)),
                false,
                oid.cloned(),
            )),
        }
    }
    for p in patches.iter().filter(|p| {
        p.old_path
            .as_deref()
            .is_none_or(|o| !stages.contains_key(o))
    }) {
        let Some(path) = p.new_path.as_deref().or(p.old_path.as_deref()) else {
            continue;
        };
        if stages.contains_key(path) {
            continue;
        }
        let got = result.get(path);
        // The whole file equals one parent although git merged it cleanly to
        // something else: the other side's changes were discarded.
        let kept = if got == ours.get(path) {
            Some("ours")
        } else if got == theirs.get(path) {
            Some("theirs")
        } else {
            None
        };
        match kept {
            Some(k) => rows.push(file_row(path, k, true, got.cloned())),
            None if p.hunks.is_empty() || p.new_path.is_none() => {
                rows.push(file_row(path, "edited", true, got.cloned()))
            }
            None => rows.extend(p.hunks.iter().map(|h| edited(path, h))),
        }
    }
    Ok(Analysis {
        base,
        tree: auto,
        conflicted: stages.len(),
        rows,
    })
}

fn insert_rows(
    c: &Connection,
    merge: Option<&str>,
    capture: Option<i64>,
    rows: &[Row],
) -> Result<()> {
    let mut st = c
        .prepare_cached(
            "INSERT INTO resolution_regions(merge_sha, capture_id, path, scope, result_start,
               result_len, conflicts, outcome, outside_conflict, result_oid)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )
        .map_err(err)?;
    for r in rows {
        st.execute(params![
            merge,
            capture,
            r.path,
            r.scope,
            r.range.map(|x| x.0),
            r.range.map(|x| x.1),
            r.conflicts,
            r.outcome,
            i64::from(r.outside),
            r.result_oid
        ])
        .map_err(err)?;
    }
    Ok(())
}

/// Reconstruct merges reachable from `head` that the store does not have,
/// newest first, at most `max` of them.
pub(crate) fn update_merges(
    store: &mut HistoryStore,
    repo: &Path,
    head: &str,
    max: usize,
) -> Result<Value> {
    if max == 0 {
        return Ok(json!({"skipped": "disabled by --max-merges 0"}));
    }
    if configures_merge_driver(repo)? {
        return Ok(json!({
            "skipped": "the repository configures a merge driver, which reconstruction would run"
        }));
    }
    let conn = store.conn_mut();
    // Failures can be cured (a deepened clone, a newer git); octopus cannot.
    conn.execute(
        "DELETE FROM merges WHERE fidelity = 'unknown' AND reason <> 'octopus merge'",
        [],
    )
    .map_err(err)?;
    let known: HashSet<String> = {
        let mut st = conn.prepare("SELECT sha FROM merges").map_err(err)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(err)?;
        rows.collect::<std::result::Result<_, _>>().map_err(err)?
    };
    let todo: Vec<Merge> = reachable_merges(repo, head)?
        .into_iter()
        .filter(|m| !known.contains(&m.sha))
        .collect();
    let pending = todo.len().saturating_sub(max);
    let (mut clean, mut conflicted, mut outside, mut unknown) = (0, 0, 0, 0);
    if !todo.is_empty() {
        let version = git_text(repo, &["version"])?.trim().to_string();
        let lab = Lab::new(repo)?;
        for batch in todo[..todo.len() - pending].chunks(BATCH) {
            let tx = conn.transaction().map_err(err)?;
            for m in batch {
                let a = analyze(&lab, m);
                match &a {
                    Err(_) => unknown += 1,
                    Ok(a) if a.conflicted > 0 => conflicted += 1,
                    Ok(a) if a.rows.is_empty() => clean += 1,
                    Ok(_) => outside += 1,
                }
                let (base, tree, n, rows, reason) = match a {
                    Ok(a) => (a.base, Some(a.tree), a.conflicted, a.rows, None),
                    Err(e) => (None, None, 0, vec![], Some(e)),
                };
                tx.execute(
                    "INSERT INTO merges(sha, parents, committed_at, base_sha, reconstructed_tree,
                       git_version, options, fidelity, reason, conflicted_paths)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        m.sha,
                        m.parents.join(" "),
                        m.committed_at,
                        base,
                        tree,
                        version,
                        OPTIONS,
                        if reason.is_some() {
                            "unknown"
                        } else {
                            "reconstructed"
                        },
                        reason,
                        n as i64
                    ],
                )
                .map_err(err)?;
                insert_rows(&tx, Some(&m.sha), None, &rows)?;
            }
            tx.commit().map_err(err)?;
        }
    }
    let linked = link_captures(conn, repo, head)?;
    Ok(json!({
        "analyzed": todo.len() - pending,
        "clean": clean,
        "with_conflicts": conflicted,
        "clean_but_edited": outside,
        "unknown": unknown,
        "pending": pending,
        "captures_linked": linked,
    }))
}

// ------------------------------------------------------------- capture ----

/// Tie captures to the commit they ended up in: a merge by its parents, a
/// replayed commit by the resolved blobs it introduced.
fn link_captures(conn: &mut Connection, repo: &Path, head: &str) -> Result<usize> {
    let open: Vec<(i64, String, String, String)> = {
        let mut st = conn
            .prepare(
                "SELECT id, operation, ours_sha, theirs_sha FROM captures WHERE commit_sha IS NULL",
            )
            .map_err(err)?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(err)?;
        rows.collect::<std::result::Result<_, _>>().map_err(err)?
    };
    let mut linked = 0;
    for (id, op, ours, theirs) in open {
        let found: Option<String> = if op == "merge" {
            conn.query_row(
                "SELECT sha FROM merges WHERE parents = ?1",
                params![format!("{ours} {theirs}")],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?
        } else {
            let blobs: BTreeSet<(String, String)> = {
                let mut st = conn
                    .prepare("SELECT path, result_oid FROM resolution_regions WHERE capture_id = ?1 AND result_oid IS NOT NULL")
                    .map_err(err)?;
                let rows = st
                    .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(err)?;
                rows.collect::<std::result::Result<_, _>>().map_err(err)?
            };
            replayed_commit(repo, head, &blobs)?
        };
        if let Some(sha) = found {
            conn.execute(
                "UPDATE captures SET commit_sha = ?1 WHERE id = ?2",
                params![sha, id],
            )
            .map_err(err)?;
            linked += 1;
        }
    }
    Ok(linked)
}

/// The oldest commit that introduced every one of these blobs.
fn replayed_commit(
    repo: &Path,
    head: &str,
    blobs: &BTreeSet<(String, String)>,
) -> Result<Option<String>> {
    let mut common: Option<Vec<String>> = None;
    for (path, oid) in blobs {
        let (code, out) = git_exec(
            repo,
            &[],
            &[
                "log",
                "--no-ext-diff",
                "--no-textconv",
                "--no-show-signature",
                "--format=%H",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                &format!("--find-object={oid}"),
                head,
                "--",
                &format!(":(top,literal){path}"),
            ],
        )?;
        if code != 0 {
            // The resolved blob was never committed.
            return Ok(None);
        }
        // Keep commits whose new side is the blob, not those replacing it.
        let text = String::from_utf8_lossy(&out);
        let (mut at, mut hits) = (String::new(), Vec::new());
        for l in text.lines() {
            if crate::pr::valid_oid(l) {
                at = l.into();
            } else if l.starts_with(':') && l.split(' ').nth(3) == Some(oid) {
                hits.push(at.clone());
            }
        }
        common = Some(match common {
            None => hits,
            Some(c) => c.into_iter().filter(|s| hits.contains(s)).collect(),
        });
    }
    Ok(common.and_then(|c| c.last().cloned()))
}

/// The operation in progress and the commit being brought in.
fn operation(repo: &Path) -> Option<(&'static str, String)> {
    [
        ("merge", "MERGE_HEAD"),
        ("rebase", "REBASE_HEAD"),
        ("cherry-pick", "CHERRY_PICK_HEAD"),
        ("revert", "REVERT_HEAD"),
    ]
    .into_iter()
    .find_map(|(op, r)| history::resolve_commit(repo, r).ok().map(|s| (op, s)))
}

const OURS: &str = "atto-index-ours";
const THEIRS: &str = "atto-index-theirs";

/// Record how the conflicts of the merge, rebase, cherry-pick or revert in
/// progress were resolved. Works before or after `git add`, until the
/// operation is committed or continued. Recording again replaces the record.
pub fn record_resolution(repo: &Path, db: &Path) -> Result<Value> {
    let (op, theirs) = operation(repo).ok_or(
        "no merge, rebase, cherry-pick or revert is in progress; record before committing or continuing it",
    )?;
    let ours = history::resolve_commit(repo, "HEAD")?;
    let top = git_text(repo, &["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(top.trim_end_matches(['\r', '\n']));
    // Unmerged entries, then those `git add` already resolved.
    let mut stages: BTreeMap<String, Stages> = BTreeMap::new();
    for flag in ["--resolve-undo", "--unmerged"] {
        let (code, out) = git_exec(&top, &[], &["ls-files", flag, "-z"])?;
        if code != 0 {
            return Err(format!("git ls-files {flag} failed (exit {code})"));
        }
        let (found, skipped) = parse_stages(out.split(|b| *b == 0).filter(|r| !r.is_empty()))?;
        if skipped > 0 {
            return Err("conflicted path is not UTF-8".into());
        }
        stages.extend(found);
    }
    if stages.is_empty() {
        return Err(format!("the {op} in progress has no conflicts to record"));
    }
    let scratch = ScratchDir::new("atto-index-capture")?;
    let mut rows = Vec::new();
    let mut unresolved = Vec::new();
    for (path, st) in &stages {
        match capture_file(&top, scratch.path(), path, st)? {
            Some(r) => rows.extend(r),
            None => unresolved.push(path.clone()),
        }
    }
    if !unresolved.is_empty() {
        return Err(format!(
            "conflict markers are still present in {}; resolve them, then record",
            unresolved.join(", ")
        ));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(err)?
        .as_secs() as i64;
    let mut store = HistoryStore::open(db)?;
    let tx = store.conn_mut().transaction().map_err(err)?;
    tx.execute(
        "DELETE FROM captures WHERE operation = ?1 AND ours_sha = ?2 AND theirs_sha = ?3",
        params![op, ours, theirs],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT INTO captures(operation, ours_sha, theirs_sha, captured_at, conflicted_paths)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![op, ours, theirs, now, stages.len() as i64],
    )
    .map_err(err)?;
    let id = tx.last_insert_rowid();
    insert_rows(&tx, None, Some(id), &rows)?;
    tx.commit().map_err(err)?;
    Ok(json!({
        "query": "hist record-resolution",
        "operation": op,
        "ours": ours,
        "theirs": theirs,
        "sides": sides(op),
        "conflicted_paths": stages.len(),
        "outcomes": rows.iter().map(|r| json!({
            "path": r.path, "outcome": r.outcome, "conflicts": r.conflicts,
            "outside_conflict": r.outside,
            "start": r.range.map(|x| x.0), "lines": r.range.map(|x| x.1),
        })).collect::<Vec<_>>(),
        "note": "linked to its commit by the next `hist update`",
    }))
}

fn sides(op: &str) -> &'static str {
    match op {
        "rebase" => "ours = the branch being rebased onto; theirs = the commit being replayed",
        "merge" => "ours = first parent; theirs = the branch being merged",
        "revert" => "ours = HEAD; theirs = the state before the reverted commit",
        _ => "ours = HEAD; theirs = the commit being picked",
    }
}

/// None when the file still has conflict markers.
fn capture_file(top: &Path, scratch: &Path, path: &str, st: &Stages) -> Result<Option<Vec<Row>>> {
    let file = top.join(path);
    let meta = std::fs::symlink_metadata(&file).ok();
    if meta.as_ref().is_some_and(|m| m.len() > MAX_FILE) {
        return Err(format!("{path}: larger than {MAX_FILE} bytes"));
    }
    let result = match meta {
        Some(m) if m.is_file() => Some(std::fs::read(&file).map_err(err)?),
        _ => None,
    };
    let Some(result) = result else {
        return Ok(Some(vec![file_row(
            path,
            file_outcome(st, None),
            false,
            None,
        )]));
    };
    let put = |name: &str, bytes: &[u8]| -> Result<String> {
        let p = scratch.join(name);
        std::fs::write(&p, bytes).map_err(err)?;
        Ok(p.to_string_lossy().into_owned())
    };
    let r = put("result", &result)?;
    let (code, oid) = git_exec(top, &[], &["hash-object", "--no-filters", "--", &r])?;
    let oid = String::from_utf8_lossy(&oid).trim().to_string();
    if code != 0 || !crate::pr::valid_oid(&oid) {
        return Err(format!("{path}: git hash-object failed"));
    }
    let whole = |oid: String| {
        Ok(Some(vec![file_row(
            path,
            file_outcome(st, Some(&oid)),
            false,
            Some(oid.clone()),
        )]))
    };
    let (Some(o), Some(t)) = (&st[1], &st[2]) else {
        return whole(oid);
    };
    let blob = |oid: &str| -> Result<Vec<u8>> {
        match git_exec(top, &[], &["cat-file", "blob", oid])? {
            (0, b) => Ok(b),
            _ => Err(format!("{path}: conflict stage is not a readable blob")),
        }
    };
    let base = st[0].as_deref().map(blob).transpose()?.unwrap_or_default();
    let (fo, fb, ft) = (
        put("ours", &blob(o)?)?,
        put("base", &base)?,
        put("theirs", &blob(t)?)?,
    );
    let (code, auto) = git_exec(
        top,
        &[],
        &[
            "merge-file",
            "-p",
            "-q",
            "--diff3",
            "-L",
            OURS,
            "-L",
            "base",
            "-L",
            THEIRS,
            &fo,
            &fb,
            &ft,
        ],
    )?;
    // 0..=127 counts conflicts; anything above is an error (binary content).
    if !(1..=127).contains(&code) {
        return whole(oid);
    }
    if has_markers(&result) {
        return Ok(None);
    }
    let a = put("auto", &auto)?;
    let (code, patch) = git_exec(
        top,
        &[],
        &[
            "diff",
            "--no-index",
            "--text",
            "-U0",
            "--diff-algorithm=myers",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--",
            &a,
            &r,
        ],
    )?;
    if code != 0 && code != 1 {
        return Err(format!("{path}: git diff failed (exit {code})"));
    }
    let mut rows = classify(
        path,
        &auto,
        &result,
        &history::hunk_headers(&patch)?,
        OURS,
        THEIRS,
    );
    for row in &mut rows {
        row.result_oid = Some(oid.clone());
    }
    Ok(Some(rows))
}

/// Opening, separator and closing markers in order, at the default size.
fn has_markers(b: &[u8]) -> bool {
    let mut want = [b"<<<<<<< ".as_slice(), b"=======", b">>>>>>> "]
        .into_iter()
        .peekable();
    for l in split_lines(b) {
        if want.peek().is_some_and(|w| l.starts_with(w)) {
            want.next();
        }
    }
    want.peek().is_none()
}

// ------------------------------------------------------------- queries ----

pub struct ResolutionsQuery<'a> {
    pub merge: Option<&'a str>,
    pub path: Option<&'a str>,
    pub outcome: Option<&'a str>,
    pub limit: usize,
}

fn region_json(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Value> {
    Ok(json!({
        "path": r.get::<_, String>(at)?,
        "scope": r.get::<_, String>(at + 1)?,
        "start": r.get::<_, Option<i64>>(at + 2)?,
        "lines": r.get::<_, Option<i64>>(at + 3)?,
        "conflicts": r.get::<_, i64>(at + 4)?,
        "outcome": r.get::<_, String>(at + 5)?,
        "outside_conflict": r.get::<_, i64>(at + 6)? == 1,
        "basis": "derived",
        "certainty": "MAY",
    }))
}

const REGION_COLS: &str = "g.path, g.scope, g.result_start, g.result_len, g.conflicts, g.outcome,
  g.outside_conflict";

/// Recorded resolutions, newest first, grouped by merge or capture.
pub fn resolutions_in_repo(repo: &Path, db: &Path, q: &ResolutionsQuery<'_>) -> Result<Value> {
    if q.limit == 0 || q.limit > MAX_LIMIT {
        return Err(format!("limit must be in 1..={MAX_LIMIT}"));
    }
    if let Some(o) = q.outcome.filter(|o| !OUTCOMES.contains(o)) {
        return Err(format!(
            "unknown outcome {o:?}; use one of {}",
            OUTCOMES.join(", ")
        ));
    }
    if let Some(p) = q.path {
        history::check_path(p)?;
    }
    let store = HistoryStore::open_readonly(db)?;
    require_tables(&store)?;
    let merge = q
        .merge
        .map(|m| history::resolve_commit(repo, m))
        .transpose()?;
    let sql = format!(
        "SELECT m.sha, c.id, coalesce(c.operation, 'merge'), coalesce(m.parents, c.ours_sha || ' ' || c.theirs_sha),
                coalesce(m.committed_at, c.captured_at) AS at, c.commit_sha, m.base_sha, {REGION_COLS}
         FROM resolution_regions g LEFT JOIN merges m ON m.sha = g.merge_sha
         LEFT JOIN captures c ON c.id = g.capture_id
         WHERE (?1 IS NULL OR m.sha = ?1 OR c.commit_sha = ?1)
           AND (?2 IS NULL OR g.path = ?2) AND (?3 IS NULL OR g.outcome = ?3)
         ORDER BY at DESC, coalesce(m.sha, ''), c.id, g.outside_conflict, g.path, g.id
         LIMIT ?4"
    );
    let mut st = store.conn().prepare(&sql).map_err(err)?;
    let mut rows = st
        .query(params![merge, q.path, q.outcome, q.limit as i64 + 1])
        .map_err(err)?;
    let mut groups: Vec<Value> = Vec::new();
    let mut last: Option<(Option<String>, Option<i64>)> = None;
    let (mut n, mut truncated) = (0, false);
    while let Some(r) = rows.next().map_err(err)? {
        if n == q.limit {
            truncated = true;
            break;
        }
        n += 1;
        let key: (Option<String>, Option<i64>) = (r.get(0).map_err(err)?, r.get(1).map_err(err)?);
        if last.as_ref() != Some(&key) {
            let op: String = r.get(2).map_err(err)?;
            let captured = key.1.is_some();
            let commit: Option<String> = if captured {
                r.get(5).map_err(err)?
            } else {
                key.0.clone()
            };
            groups.push(json!({
                "commit": commit,
                "operation": op,
                "sides": sides(&op),
                "between": r.get::<_, String>(3).map_err(err)?.split(' ').collect::<Vec<_>>(),
                "base": r.get::<_, Option<String>>(6).map_err(err)?,
                "at": r.get::<_, i64>(4).map_err(err)?,
                "fidelity": if captured { "captured" } else { "reconstructed" },
                "regions": [],
            }));
            last = Some(key);
        }
        let region = region_json(r, 7).map_err(err)?;
        if let Some(a) = groups.last_mut().and_then(|g| g["regions"].as_array_mut()) {
            a.push(region);
        }
    }
    let count =
        |sql: &str| -> Result<i64> { store.conn().query_row(sql, [], |r| r.get(0)).map_err(err) };
    Ok(json!({
        "query": "hist resolutions",
        "merge": merge,
        "path": q.path,
        "outcome": q.outcome,
        "resolutions": groups,
        "regions": n,
        "truncated": truncated,
        "store": {
            "merges": count("SELECT count(*) FROM merges")?,
            "merges_with_conflicts": count("SELECT count(*) FROM merges WHERE conflicted_paths > 0")?,
            "merges_unknown": count("SELECT count(*) FROM merges WHERE fidelity = 'unknown'")?,
            "captures": count("SELECT count(*) FROM captures")?,
        },
        "gaps": [
            "reconstructed with this machine's git and pinned options; the original merge may have differed",
            "lines refer to the merge commit, not to HEAD",
            "rebase and cherry-pick conflicts appear only if `hist record-resolution` ran",
        ],
    }))
}

fn has_tables(store: &HistoryStore) -> Result<bool> {
    store
        .conn()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'resolution_regions'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .map_err(err)
}

fn require_tables(store: &HistoryStore) -> Result<()> {
    if has_tables(store)? {
        Ok(())
    } else {
        Err("this history store predates resolution records; run `atto-index hist update`".into())
    }
}

/// A resolution near a line of the indexed HEAD.
pub(crate) struct Near {
    pub sha: String,
    pub committed_at: i64,
    pub is_merge: bool,
    pub distance: Option<i64>,
    pub outcome: String,
    pub outside: bool,
    pub json: Value,
}

/// Commits whose resolutions of `path` are mapped to HEAD per query.
const MAX_MAPPED: usize = 50;

/// Resolutions within `radius` lines of `path:line`, carried to `head` by one
/// diff per commit. Returns them and whether older commits were left out.
pub(crate) fn near(
    store: &HistoryStore,
    repo: &Path,
    head: &str,
    path: &str,
    line: i64,
    radius: i64,
) -> Result<(Vec<Near>, bool)> {
    if !has_tables(store)? {
        return Ok((vec![], false));
    }
    let sql = format!(
        "SELECT coalesce(m.sha, c.commit_sha) AS sha, coalesce(m.committed_at, c.captured_at) AS at,
                coalesce(c.operation, 'merge'), g.capture_id IS NOT NULL, {REGION_COLS}
         FROM resolution_regions g LEFT JOIN merges m ON m.sha = g.merge_sha
         LEFT JOIN captures c ON c.id = g.capture_id
         WHERE g.path = ?1 AND coalesce(m.sha, c.commit_sha) IS NOT NULL
           -- A captured merge is known first hand; skip its reconstruction.
           AND NOT EXISTS (SELECT 1 FROM captures x WHERE x.commit_sha = g.merge_sha)
         ORDER BY at DESC, sha, g.id"
    );
    let mut st = store.conn().prepare(&sql).map_err(err)?;
    let mut rows = st.query(params![path]).map_err(err)?;
    let mut maps: HashMap<String, Option<Vec<Hunk>>> = HashMap::new();
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(err)? {
        let sha: String = r.get(0).map_err(err)?;
        let op: String = r.get(2).map_err(err)?;
        let mut region = region_json(r, 4).map_err(err)?;
        region["fidelity"] = json!(if r.get::<_, bool>(3).map_err(err)? {
            "captured"
        } else {
            "reconstructed"
        });
        region["operation"] = json!(op);
        let outside = region["outside_conflict"] == true;
        let distance = match (region["start"].as_i64(), region["lines"].as_i64()) {
            (Some(start), Some(len)) => {
                if !maps.contains_key(&sha) {
                    if maps.len() == MAX_MAPPED {
                        return Ok((out, true));
                    }
                    let hunks = history::path_hunks(repo, &sha, head, path)?;
                    maps.insert(sha.clone(), hunks);
                }
                let Some(hunks) = &maps[&sha] else { continue };
                // The surviving lines on either side; a pure deletion at
                // `start` sits between `start` and `start + 1`.
                let (above, below) = if len == 0 && outside {
                    (start, start + 1)
                } else {
                    (start - 1, start + len)
                };
                let (Some(a), Some(b)) = (map_line(hunks, above), map_line(hunks, below)) else {
                    continue;
                };
                let d = (a + 1 - line).max(line - (b - 1)).max(0);
                if d > radius {
                    continue;
                }
                region["head_region"] = json!({"above": a, "below": b});
                Some(d)
            }
            // A side discarded for the whole file concerns every line.
            _ if outside => None,
            _ => continue,
        };
        out.push(Near {
            committed_at: r.get(1).map_err(err)?,
            is_merge: op == "merge",
            distance,
            outcome: region["outcome"].as_str().unwrap_or("unknown").into(),
            outside,
            json: region,
            sha,
        });
    }
    Ok((out, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = (&'static str, Option<(i64, i64)>, bool);

    fn outcome(result: &str, hunks: &[(i64, i64, i64, i64)]) -> Vec<Outcome> {
        let auto = "top\n<<<<<<< A\no1\no2\n||||||| base\nb\n=======\nt\n>>>>>>> B\nend\n";
        let hs: Vec<Hunk> = hunks
            .iter()
            .map(|h| Hunk {
                old_start: h.0,
                old_len: h.1,
                new_start: h.2,
                new_len: h.3,
                whitespace_only: false,
            })
            .collect();
        classify("p", auto.as_bytes(), result.as_bytes(), &hs, "A", "B")
            .into_iter()
            .map(|r| (r.outcome, r.range, r.outside))
            .collect()
    }

    #[test]
    fn outcomes_of_one_region() {
        let ours = outcome("top\no1\no2\nend\n", &[(2, 1, 1, 0), (5, 5, 3, 0)]);
        assert_eq!(ours, [("ours", Some((2, 2)), false)]);
        let theirs = outcome("top\nt\nend\n", &[(2, 6, 1, 0), (9, 1, 2, 0)]);
        assert_eq!(theirs, [("theirs", Some((2, 1)), false)]);
        assert_eq!(
            outcome("top\nt\no1\no2\nend\n", &[(2, 8, 2, 3)])[0].0,
            "both"
        );
        assert_eq!(outcome("top\nb\nend\n", &[(2, 8, 2, 1)])[0].0, "base");
        assert_eq!(
            outcome("top\nend\n", &[(2, 8, 1, 0)]),
            [("dropped", Some((2, 0)), false)]
        );
        assert_eq!(
            outcome("top\nnew\nend\n", &[(2, 8, 2, 1)])[0].0,
            "rewritten"
        );
        // The resolver also changed the line above: still one resolution.
        assert_eq!(
            outcome("TOP\nt\nend\n", &[(1, 9, 1, 2)]),
            [("rewritten", Some((1, 2)), false)]
        );
    }

    #[test]
    fn edits_outside_and_committed_markers() {
        let rows = outcome("top\nt\nEND\n", &[(2, 6, 1, 0), (9, 2, 3, 1)]);
        assert_eq!(rows.len(), 1);
        let auto = "top\n<<<<<<< A\no1\no2\n||||||| base\nb\n=======\nt\n>>>>>>> B\nend\n";
        assert_eq!(outcome(auto, &[])[0].0, "markers_committed");
        let more = format!("{auto}extra\n");
        let rows = outcome(&more, &[(10, 0, 11, 1)]);
        assert_eq!(rows[1], ("edited", Some((11, 1)), true));
    }

    #[test]
    fn marker_like_source_text_is_not_a_marker() {
        let text = b"<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> other\n";
        assert!(regions(&split_lines(text), "A", "B").is_empty());
        let ambiguous = b"<<<<<<< A\nx\n||||||| b\n=======\n=======\ny\n>>>>>>> B\n";
        assert!(regions(&split_lines(ambiguous), "A", "B")[0].ambiguous);
        assert!(has_markers(text));
        assert!(!has_markers(b"Title\n=======\n"));
    }

    #[test]
    fn whole_file_outcomes() {
        let s = |b: Option<&str>, o: Option<&str>, t: Option<&str>| {
            [b, o, t].map(|x| x.map(str::to_string))
        };
        assert_eq!(
            file_outcome(&s(Some("b"), Some("o"), None), Some("o")),
            "ours"
        );
        assert_eq!(file_outcome(&s(Some("b"), Some("o"), None), None), "theirs");
        assert_eq!(file_outcome(&s(Some("b"), None, Some("t")), None), "ours");
        assert_eq!(
            file_outcome(&s(Some("b"), Some("o"), Some("t")), None),
            "dropped"
        );
        assert_eq!(
            file_outcome(&s(Some("b"), Some("o"), Some("t")), Some("x")),
            "rewritten"
        );
    }
}
