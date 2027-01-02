//! Git-only change history: milestone H0 of `docs/CHANGE_HISTORY_RFC.md`.
//!
//! `atto-index hist update` walks first-parent history and records, for every
//! commit, the `-U0` hunks of its diff against its first parent and the
//! seams around them: the last unchanged line above a hunk, the first
//! unchanged line below it, or, for a pure deletion, the point the deleted
//! lines collapsed onto. Blame cannot see a deletion point; this store can.
//!
//! Seams are recorded in the coordinates of the commit that made them and
//! carried forward to the indexed HEAD as *anchors*. Within one update the
//! anchors of newly ingested commits are carried commit by commit through
//! the following first-parent diffs; anchors that already existed are
//! carried by one `git diff-tree -M OLD_HEAD NEW_HEAD`. A line above a hunk
//! stays put, a line below shifts by the hunk's length difference, and a line
//! inside a rewritten region becomes `lost` with `lost_at_sha`.
//!
//! Everything this module records is `basis: derived` (computed from git
//! objects by a stated rule) and never claims a commit caused anything.
//! `hist suspects` adds function-level channels from [`crate::history_fn`]
//! once `hist facts` has run.
//!
//! Every Git call goes through [`crate::process::run_bounded`] with the
//! scrubbed environment of `pr.rs`, validated refs, no shell, plumbing
//! commands only, and hooks, fsmonitor, external diff and textconv disabled.
//! `history.sqlite` is a derived cache: deleting it loses nothing that
//! `hist update` cannot rebuild from git, except resolutions captured by
//! `hist record-resolution` (see [`crate::history_merge`]).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{err, Result};

pub const SCHEMA: &str = "atto-history-v1";
pub const DEFAULT_MAX_COMMITS: usize = 10_000;
pub const MAX_COMMITS_LIMIT: usize = 1_000_000;
pub const DEFAULT_RADIUS: i64 = 5;
pub const MAX_RADIUS: i64 = 1_000;
pub const DEFAULT_SUSPECTS_LIMIT: usize = 20;
pub const MAX_SUSPECTS_LIMIT: usize = 500;
pub const DEFAULT_SEAMS_LIMIT: usize = 200;
pub const MAX_SEAMS_LIMIT: usize = 2_000;
/// Rename detection limit pinned on the command line so local configuration
/// cannot change which renames are found.
const RENAME_LIMIT: &str = "-l1000";
const CHECK_ATTR_CHUNK: usize = 200;
const DIFF_CHUNK: usize = 200;

// Placeholder ranking weights (RFC "Ranking"): replaced only by measurement.
const W_PROXIMITY: i64 = 10;
const W_EDGE_DELETION_POINT: i64 = 2;
const W_EDGE_BELOW: i64 = 1;
const W_EDGE_ABOVE: i64 = 0;
const W_WHITESPACE_ONLY: i64 = -100;
const W_GENERATED: i64 = -100;
const W_ADDITIONAL_REASON: i64 = 1;
const MAX_ADDITIONAL_REASONS: i64 = 5;
/// A large commit can touch hundreds of upstream functions; list the best.
const MAX_LISTED_REASONS: usize = 12;

pub fn default_db(root: &Path) -> PathBuf {
    root.join(".atto").join("index").join("history.sqlite")
}

// ---------------------------------------------------------------- git ----

fn git_output(
    repo: &Path,
    env: &[(&'static str, std::ffi::OsString)],
    args: &[&str],
    stdin: std::process::Stdio,
) -> Result<crate::process::Output> {
    let mut cmd = crate::pr::git_command(repo);
    cmd.envs(env.iter().map(|(k, v)| (k, v)));
    cmd.args([
        "-c",
        if cfg!(windows) {
            "core.hooksPath=NUL"
        } else {
            "core.hooksPath=/dev/null"
        },
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.quotePath=false",
        "--no-pager",
    ]);
    cmd.args(args);
    let sub = args.first().copied().unwrap_or("git");
    let o = crate::process::run_bounded_from(
        &mut cmd,
        stdin,
        crate::process::GIT_TIMEOUT,
        Some(crate::process::DEFAULT_STDOUT_LIMIT),
        crate::process::STDERR_LIMIT,
    )
    .map_err(|e| format!("git {sub}: {e}"))?;
    refuse_partial(sub, &o.stdout_capture)?;
    Ok(o)
}

fn refuse_partial(sub: &str, stdout: &crate::process::Capture) -> Result<()> {
    match stdout.problem() {
        None => Ok(()),
        Some(problem) => Err(format!(
            "git {sub} {problem}; history update refused rather than recording a partial diff"
        )),
    }
}

/// Exit code and stdout, for commands whose nonzero codes are answers.
pub(crate) fn git_exec(
    repo: &Path,
    env: &[(&'static str, std::ffi::OsString)],
    args: &[&str],
) -> Result<(i32, Vec<u8>)> {
    let o = git_output(repo, env, args, std::process::Stdio::null())?;
    Ok((o.code.unwrap_or(-1), o.stdout))
}

pub(crate) fn git_bytes(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    git_bytes_in(repo, &[], args)
}

fn git_bytes_in(
    repo: &Path,
    env: &[(&'static str, std::ffi::OsString)],
    args: &[&str],
) -> Result<Vec<u8>> {
    git_bytes_from(repo, env, args, std::process::Stdio::null())
}

pub(crate) fn git_bytes_from(
    repo: &Path,
    env: &[(&'static str, std::ffi::OsString)],
    args: &[&str],
    stdin: std::process::Stdio,
) -> Result<Vec<u8>> {
    let sub = args.first().copied().unwrap_or("git");
    let o = git_output(repo, env, args, stdin)?;
    if o.code != Some(0) {
        let stderr = o.stderr_lossy();
        let first = stderr.lines().next().unwrap_or("");
        return Err(format!(
            "git {sub} failed (exit {}){}{first}",
            o.code.unwrap_or(-1),
            if first.is_empty() { "" } else { ": " }
        ));
    }
    Ok(o.stdout)
}

pub(crate) fn git_text(repo: &Path, args: &[&str]) -> Result<String> {
    String::from_utf8(git_bytes(repo, args)?).map_err(|_| "git output is not UTF-8".into())
}

/// Resolve a validated ref to a full commit id.
pub fn resolve_commit(repo: &Path, rev: &str) -> Result<String> {
    if !crate::pr::valid_ref(rev) {
        return Err(format!("invalid Git ref: {rev:?}"));
    }
    let spec = format!("{rev}^{{commit}}");
    // Only Git's own refusal means "no such commit". Output that was not
    // captured says nothing about the ref, so that error passes through.
    let (code, out) = git_exec(
        repo,
        &[],
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ],
    )?;
    if code != 0 {
        return Err(format!("cannot resolve {rev:?} to a commit"));
    }
    let sha = String::from_utf8_lossy(&out).trim().to_string();
    if !crate::pr::valid_oid(&sha) {
        return Err(format!("{rev:?} did not resolve to a commit id"));
    }
    Ok(sha)
}

/// An error here must not read as "no": a missing commit means rewritten
/// history, and drops the anchors that were carried up to it.
fn commit_exists(repo: &Path, sha: &str) -> Result<bool> {
    Ok(crate::pr::valid_oid(sha)
        && git_exec(
            repo,
            &[],
            &["cat-file", "-e", &format!("{sha}^{{commit}}")],
        )?
        .0 == 0)
}

#[derive(Clone, Debug)]
pub(crate) struct CommitMeta {
    pub(crate) sha: String,
    pub(crate) parents: Vec<String>,
    committed_at: i64,
}

/// First-parent commits reachable from `head` and not from `old`, oldest
/// first, at most `max` of the newest, optionally only those that change a
/// path matching `pathspec`. Returns (commits, truncated).
pub(crate) fn first_parent_commits(
    repo: &Path,
    head: &str,
    old: Option<&str>,
    max: usize,
    pathspec: Option<&str>,
) -> Result<(Vec<CommitMeta>, bool)> {
    let count = format!("--max-count={}", max + 1);
    let mut args = vec![
        "rev-list",
        "--first-parent",
        "--no-commit-header",
        "--format=%H %P %ct",
        &count,
        head,
    ];
    if let Some(o) = old {
        args.push("--not");
        args.push(o);
    }
    if let Some(p) = pathspec {
        args.extend(["--", p]);
    }
    let out = git_text(repo, &args)?;
    let mut commits = Vec::new();
    for line in out.lines().filter(|l| !l.is_empty()) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 2
            || fields[..fields.len() - 1]
                .iter()
                .any(|f| !crate::pr::valid_oid(f))
        {
            return Err("malformed rev-list record".into());
        }
        let committed_at = fields[fields.len() - 1]
            .parse::<i64>()
            .map_err(|_| "malformed commit timestamp")?;
        commits.push(CommitMeta {
            sha: fields[0].to_string(),
            parents: fields[1..fields.len() - 1]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            committed_at,
        });
    }
    let truncated = commits.len() > max;
    commits.truncate(max);
    commits.reverse();
    Ok((commits, truncated))
}

// ---------------------------------------------------------- diff parse ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: i64,
    pub old_len: i64,
    pub new_start: i64,
    pub new_len: i64,
    /// The removed and added lines are equal, line for line, once all
    /// whitespace is removed (the change disappears under `git diff -w`).
    pub whitespace_only: bool,
}

impl Hunk {
    pub fn kind(&self) -> &'static str {
        if self.old_len == 0 {
            "add"
        } else if self.new_len == 0 {
            "delete"
        } else {
            "modify"
        }
    }
}

#[derive(Clone, Debug)]
pub struct FilePatch {
    /// Raw status letter: A, C, D, M, R or T.
    pub status: char,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub binary: bool,
    /// Gitlinks, typechanges and non-UTF-8 paths carry no line hunks.
    pub unsupported: bool,
    pub hunks: Vec<Hunk>,
}

fn take_nul<'a>(bytes: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    let rest = &bytes[*pos..];
    let end = rest
        .iter()
        .position(|b| *b == 0)
        .ok_or("unterminated raw diff record")?;
    *pos += end + 1;
    Ok(&rest[..end])
}

fn parse_hunk_header(line: &str) -> Option<(i64, i64, i64, i64)> {
    let rest = line.strip_prefix("@@ -")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let range = |s: &str| -> Option<(i64, i64)> {
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let (os, ol) = range(old)?;
    let (ns, nl) = range(new)?;
    if os < 0 || ol < 0 || ns < 0 || nl < 0 || (ol == 0 && nl == 0) {
        return None;
    }
    Some((os, ol, ns, nl))
}

fn strip_ws(line: &[u8]) -> String {
    String::from_utf8_lossy(line)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Parse `git diff-tree -r --raw -p -z -U0` output. Paths come from the
/// NUL-delimited raw records (exact, never quoted); hunks from the patch
/// sections, which git emits in the same order (a typechange as two).
pub fn parse_diff(out: &[u8]) -> Result<Vec<FilePatch>> {
    let mut pos = 0;
    let mut files = Vec::new();
    while pos < out.len() && out[pos] == b':' {
        let meta = std::str::from_utf8(take_nul(out, &mut pos)?)
            .map_err(|_| "malformed raw diff record")?;
        let fields: Vec<&str> = meta[1..].split(' ').collect();
        if fields.len() != 5 {
            return Err("malformed raw diff record".into());
        }
        let status = fields[4].chars().next().ok_or("missing diff status")?;
        let first = take_nul(out, &mut pos)?;
        let second = if matches!(status, 'R' | 'C') {
            Some(take_nul(out, &mut pos)?)
        } else {
            None
        };
        let utf8 = |b: &[u8]| std::str::from_utf8(b).ok().map(str::to_string);
        let (old_path, new_path, bad) = match (status, second) {
            ('A', None) => (None, utf8(first), utf8(first).is_none()),
            ('D', None) => (utf8(first), None, utf8(first).is_none()),
            ('M' | 'T', None) => (utf8(first), utf8(first), utf8(first).is_none()),
            ('R' | 'C', Some(to)) => (
                utf8(first),
                utf8(to),
                utf8(first).is_none() || utf8(to).is_none(),
            ),
            _ => return Err(format!("unsupported diff status {status:?}")),
        };
        let gitlink = fields[0] == "160000" || fields[1] == "160000";
        files.push(FilePatch {
            status,
            old_path,
            new_path,
            binary: false,
            unsupported: bad || gitlink || status == 'T',
            hunks: Vec::new(),
        });
    }
    if files.is_empty() {
        return if out.iter().all(|b| *b == 0 || *b == b'\n') {
            Ok(files)
        } else {
            Err("diff output has no raw inventory".into())
        };
    }
    if pos < out.len() && matches!(out[pos], 0 | b'\n') {
        pos += 1;
    }
    let lines: Vec<&[u8]> = out[pos..].split(|b| *b == b'\n').collect();
    // Section i belongs to file owner[i]; a typechange owns two sections.
    let mut owner = Vec::new();
    for (i, f) in files.iter().enumerate() {
        owner.push(i);
        if f.status == 'T' {
            owner.push(i);
        }
    }
    let mut section: Option<usize> = None;
    let mut seen = 0usize;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.starts_with(b"diff --git ") {
            if seen >= owner.len() {
                return Err("diff has more patch sections than raw records".into());
            }
            section = Some(owner[seen]);
            seen += 1;
            continue;
        }
        let Some(f) = section else {
            if line.is_empty() {
                continue;
            }
            return Err("diff patch text before first section".into());
        };
        if line.starts_with(b"Binary files ") || line.starts_with(b"GIT binary patch") {
            files[f].binary = true;
            continue;
        }
        if !line.starts_with(b"@@ ") {
            continue;
        }
        let header = std::str::from_utf8(line).map_err(|_| "malformed hunk header")?;
        let (os, ol, ns, nl) = parse_hunk_header(header).ok_or("malformed hunk header")?;
        let mut removed = Vec::new();
        let mut added = Vec::new();
        while (removed.len() as i64) < ol || (added.len() as i64) < nl {
            let body = *lines.get(i).ok_or("truncated hunk body")?;
            i += 1;
            match body.first() {
                Some(b'-') if (removed.len() as i64) < ol => removed.push(strip_ws(&body[1..])),
                Some(b'+') if (added.len() as i64) < nl => added.push(strip_ws(&body[1..])),
                Some(b'\\') => {}
                _ => return Err("hunk body does not match its header".into()),
            }
        }
        while lines.get(i).is_some_and(|l| l.first() == Some(&b'\\')) {
            i += 1;
        }
        files[f].hunks.push(Hunk {
            old_start: os,
            old_len: ol,
            new_start: ns,
            new_len: nl,
            whitespace_only: ol == nl && removed == added,
        });
    }
    if seen != owner.len() {
        return Err("raw and patch inventories disagree".into());
    }
    for f in &mut files {
        if f.unsupported {
            f.hunks.clear();
        }
    }
    Ok(files)
}

pub(crate) fn diff(repo: &Path, from: Option<&str>, to: &str, copies: bool) -> Result<Vec<FilePatch>> {
    diff_with(repo, &[], from, to, copies, None)
}

const DIFF_ARGS: [&str; 14] = [
    "diff-tree",
    "-r",
    "--raw",
    "-p",
    "-z",
    "-U0",
    "-M",
    RENAME_LIMIT,
    "--diff-algorithm=myers",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-relative",
    "--ignore-submodules=none",
];

/// What each of `commits` did to one literal path, as `diff_with` against its
/// first parent would say, from one git process per call.
fn path_diffs(repo: &Path, commits: &[CommitMeta], path: &str) -> Result<Vec<Vec<FilePatch>>> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    // A commit followed by other ids is compared with those as its parents.
    let input: String = commits
        .iter()
        .map(|c| format!("{} {}\n", c.sha, c.parents.first().map_or("", String::as_str)))
        .collect();
    let scratch = crate::update::ScratchDir::new("atto-index-history")?;
    let list = scratch.path().join("commits");
    std::fs::write(&list, input).map_err(err)?;
    let input = std::fs::File::open(&list).map_err(err)?;
    let mut args = DIFF_ARGS.to_vec();
    let literal = format!(":(top,literal){path}");
    args.extend(["--root", "--always", "--stdin", "--", &literal]);
    let out = git_bytes_from(repo, &[], &args, input.into())?;
    // `--always` prints every commit id, in input order, ended by a NUL.
    let mut at = Vec::with_capacity(commits.len() + 1);
    let mut from = 0;
    for c in commits {
        let header = format!("{}\0", c.sha);
        let found = out[from..]
            .windows(header.len())
            .position(|w| w == header.as_bytes())
            .ok_or("git diff-tree left out a commit")?;
        at.push((from + found, from + found + header.len()));
        from += found + header.len();
    }
    (0..commits.len())
        .map(|i| {
            let end = at.get(i + 1).map_or(out.len(), |n| n.0);
            parse_diff(&out[at[i].1..end])
        })
        .collect()
}

/// `diff` with extra environment, optionally limited to one literal path.
pub(crate) fn diff_with(
    repo: &Path,
    env: &[(&'static str, std::ffi::OsString)],
    from: Option<&str>,
    to: &str,
    copies: bool,
    path: Option<&str>,
) -> Result<Vec<FilePatch>> {
    let mut args = DIFF_ARGS.to_vec();
    args.push("--no-commit-id");
    if copies {
        args.push("-C");
    }
    match from {
        Some(f) => {
            args.push(f);
            args.push(to);
        }
        None => {
            args.push("--root");
            args.push(to);
        }
    }
    let literal = path.map(|p| format!(":(top,literal){p}"));
    if let Some(p) = &literal {
        args.push("--");
        args.push(p);
    }
    parse_diff(&git_bytes_in(repo, env, &args)?)
}

/// Hunks of one path from `from` to `head`. None when `from` is not in
/// `head`'s history or the path has no line mapping (deleted, binary).
pub(crate) fn path_hunks(
    repo: &Path,
    from: &str,
    head: &str,
    path: &str,
) -> Result<Option<Vec<Hunk>>> {
    if !commit_exists(repo, from)?
        || git_exec(repo, &[], &["merge-base", "--is-ancestor", from, head])?.0 != 0
    {
        return Ok(None);
    }
    Ok(match diff_with(repo, &[], Some(from), head, false, Some(path))?.pop() {
        None => Some(vec![]),
        Some(p) if p.new_path.is_none() || p.binary || p.unsupported => None,
        Some(p) => Some(p.hunks),
    })
}

/// Hunk positions of a single-file `-U0` patch. Content lines always start
/// with `+`, `-` or a backslash, so `@@` can only open a header.
pub(crate) fn hunk_headers(patch: &[u8]) -> Result<Vec<Hunk>> {
    patch
        .split(|b| *b == b'\n')
        .filter(|l| l.starts_with(b"@@ "))
        .map(|l| {
            let (old_start, old_len, new_start, new_len) =
                parse_hunk_header(&String::from_utf8_lossy(l)).ok_or("malformed hunk header")?;
            Ok(Hunk {
                old_start,
                old_len,
                new_start,
                new_len,
                whitespace_only: false,
            })
        })
        .collect()
}

/// Paths a commit marks `linguist-generated` in its own `.gitattributes`.
pub(crate) fn linguist_generated(repo: &Path, sha: &str, paths: &[&str]) -> Result<HashSet<String>> {
    let mut out = HashSet::new();
    let source = format!("--source={sha}");
    for chunk in paths.chunks(CHECK_ATTR_CHUNK) {
        let mut args = vec!["check-attr", "-z", &source, "linguist-generated", "--"];
        args.extend(chunk.iter().copied());
        let text = git_text(repo, &args)?;
        let fields: Vec<&str> = text.split_terminator('\0').collect();
        if fields.len() % 3 != 0 {
            return Err("malformed check-attr output".into());
        }
        for t in fields.chunks(3) {
            if matches!(t[2], "set" | "true") {
                out.insert(t[0].to_string());
            }
        }
    }
    Ok(out)
}

/// Configured generated-path patterns: `dir/` (prefix), `*.ext` (suffix) or
/// an exact path or file name.
pub fn matches_generated(pattern: &str, path: &str) -> bool {
    if let Some(dir) = pattern.strip_suffix('/') {
        path.starts_with(&format!("{dir}/"))
    } else if let Some(ext) = pattern.strip_prefix('*') {
        path.ends_with(ext)
    } else {
        path == pattern || path.ends_with(&format!("/{pattern}"))
    }
}

pub fn valid_pattern(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.len() <= 256
        && !pattern.starts_with('-')
        && !pattern.chars().any(|c| c.is_control())
        && pattern.matches('*').count() <= usize::from(pattern.starts_with('*'))
}

// ------------------------------------------------------------- anchors ----

/// Map line `line` of the old side of `hunks` to the new side. `None` when
/// the line was inside a removed or rewritten region. Line 0 (above the
/// first line) never moves.
pub fn map_line(hunks: &[Hunk], line: i64) -> Option<i64> {
    let mut delta = 0;
    for h in hunks {
        if h.old_len > 0 {
            let end = h.old_start + h.old_len - 1;
            if (h.old_start..=end).contains(&line) {
                return None;
            }
            if end < line {
                delta += h.new_len - h.old_len;
            }
        } else if h.old_start < line {
            delta += h.new_len;
        }
    }
    Some(line + delta)
}

#[derive(Clone, Debug)]
struct Anchor {
    seam_id: i64,
    path: Option<String>,
    line: Option<i64>,
    state: &'static str,
    certainty: &'static str,
    lost_at: Option<String>,
}

fn state_name(s: &str) -> &'static str {
    match s {
        "tracked" => "tracked",
        "shifted_by_rename" => "shifted_by_rename",
        _ => "lost",
    }
}

/// Apply one diff to anchors expressed in its old coordinates. `exact` is
/// false when the diff spans several commits (git may align lines
/// differently from the commit-by-commit chain).
fn carry(anchors: &mut [Anchor], patches: &[FilePatch], at: &str, exact: bool) {
    let mut by_old: HashMap<&str, &FilePatch> = HashMap::new();
    for p in patches {
        if p.status == 'A' || p.status == 'C' {
            continue;
        }
        if let Some(old) = p.old_path.as_deref() {
            by_old.insert(old, p);
        }
    }
    for a in anchors.iter_mut() {
        let (Some(path), Some(line)) = (a.path.as_deref(), a.line) else {
            continue;
        };
        let Some(p) = by_old.get(path) else {
            continue;
        };
        let mapped = if p.status == 'D' || p.unsupported || p.binary {
            None
        } else {
            map_line(&p.hunks, line)
        };
        match mapped {
            None => {
                a.line = None;
                a.state = "lost";
                a.lost_at = Some(at.to_string());
            }
            Some(l) => {
                a.line = Some(l);
                if p.status == 'R' {
                    a.path = p.new_path.clone();
                    a.state = "shifted_by_rename";
                    a.certainty = "MAY";
                }
                if !exact && !p.hunks.is_empty() {
                    a.certainty = "MAY";
                }
            }
        }
    }
}

// --------------------------------------------------------------- store ----

pub struct HistoryStore {
    conn: Connection,
}

const DDL: &str = "
CREATE TABLE IF NOT EXISTS meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS commits (
  sha          TEXT PRIMARY KEY,
  patch_id     TEXT,
  parents      TEXT NOT NULL,
  committed_at INTEGER NOT NULL,
  is_merge     INTEGER NOT NULL CHECK (is_merge IN (0, 1)),
  pr_number    INTEGER,
  facts_state  TEXT NOT NULL CHECK (facts_state IN ('none', 'partial', 'complete'))
);
CREATE TABLE IF NOT EXISTS hunks (
  id              INTEGER PRIMARY KEY,
  sha             TEXT NOT NULL REFERENCES commits(sha),
  parent_sha      TEXT NOT NULL,
  old_path        TEXT,
  new_path        TEXT,
  old_start       INTEGER NOT NULL,
  old_len         INTEGER NOT NULL,
  new_start       INTEGER NOT NULL,
  new_len         INTEGER NOT NULL,
  kind            TEXT NOT NULL CHECK (kind IN ('add', 'delete', 'modify')),
  whitespace_only INTEGER NOT NULL CHECK (whitespace_only IN (0, 1)),
  generated       INTEGER NOT NULL CHECK (generated IN (0, 1))
);
CREATE INDEX IF NOT EXISTS hunks_sha ON hunks(sha);
CREATE TABLE IF NOT EXISTS seams (
  id      INTEGER PRIMARY KEY,
  hunk_id INTEGER NOT NULL REFERENCES hunks(id),
  edge    TEXT NOT NULL CHECK (edge IN ('above', 'below', 'deletion_point')),
  line    INTEGER NOT NULL CHECK (line >= 0)
);
CREATE INDEX IF NOT EXISTS seams_hunk ON seams(hunk_id);
CREATE TABLE IF NOT EXISTS anchors (
  seam_id     INTEGER PRIMARY KEY REFERENCES seams(id),
  head_sha    TEXT NOT NULL,
  path        TEXT,
  line        INTEGER,
  state       TEXT NOT NULL CHECK (state IN ('tracked', 'shifted_by_rename', 'lost')),
  certainty   TEXT NOT NULL CHECK (certainty IN ('EXACT', 'MAY')),
  lost_at_sha TEXT,
  CHECK ((state = 'lost') = (line IS NULL)),
  CHECK ((state = 'lost') = (lost_at_sha IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS anchors_path_line ON anchors(path, line);
CREATE TRIGGER IF NOT EXISTS commits_append_only_u BEFORE UPDATE ON commits
  BEGIN SELECT RAISE(ABORT, 'history commits are append-only'); END;
CREATE TRIGGER IF NOT EXISTS commits_append_only_d BEFORE DELETE ON commits
  BEGIN SELECT RAISE(ABORT, 'history commits are append-only'); END;
CREATE TRIGGER IF NOT EXISTS hunks_append_only_u BEFORE UPDATE ON hunks
  BEGIN SELECT RAISE(ABORT, 'history hunks are append-only'); END;
CREATE TRIGGER IF NOT EXISTS hunks_append_only_d BEFORE DELETE ON hunks
  BEGIN SELECT RAISE(ABORT, 'history hunks are append-only'); END;
CREATE TRIGGER IF NOT EXISTS seams_append_only_u BEFORE UPDATE ON seams
  BEGIN SELECT RAISE(ABORT, 'history seams are append-only'); END;
CREATE TRIGGER IF NOT EXISTS seams_append_only_d BEFORE DELETE ON seams
  BEGIN SELECT RAISE(ABORT, 'history seams are append-only'); END;
";

impl HistoryStore {
    pub fn open(path: &Path) -> Result<HistoryStore> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                crate::store::create_private_dir_all(dir)?;
            }
        }
        let conn = Connection::open(path).map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_millis(2_000))
            .map_err(err)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;",
        )
        .map_err(err)?;
        let s = HistoryStore { conn };
        s.check_schema(true)?;
        #[cfg(unix)]
        {
            // Seams carry paths and commit ids of private source; owner-only.
            crate::store::restrict_owner_only(path)?;
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = path.as_os_str().to_os_string();
                sidecar.push(suffix);
                crate::store::restrict_owner_only(Path::new(&sidecar))?;
            }
        }
        Ok(s)
    }

    pub fn open_readonly(path: &Path) -> Result<HistoryStore> {
        if !path.is_file() {
            return Err(format!(
                "{}: no history store (run `atto-index hist update` first)",
                path.display()
            ));
        }
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_millis(250))
            .map_err(err)?;
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")
            .map_err(err)?;
        let s = HistoryStore { conn };
        s.check_schema(false)?;
        Ok(s)
    }

    fn check_schema(&self, create: bool) -> Result<()> {
        let has_meta: bool = self
            .conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='meta'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map_err(err)?
            > 0;
        if has_meta {
            let schema: Option<String> = self
                .conn
                .query_row("SELECT value FROM meta WHERE key='schema'", [], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(err)?;
            if schema.as_deref() != Some(SCHEMA) {
                return Err(format!(
                    "history store schema {schema:?} is not {SCHEMA}; delete history.sqlite and run `hist update` to rebuild"
                ));
            }
            if create {
                self.conn.execute_batch(DDL).map_err(err)?;
                self.conn
                    .execute_batch(crate::history_merge::DDL)
                    .map_err(err)?;
                self.conn
                    .execute_batch(crate::history_fn::DDL)
                    .map_err(err)?;
            }
            return Ok(());
        }
        if !create {
            return Err("not a history store".into());
        }
        self.conn.execute_batch(DDL).map_err(err)?;
        self.conn
            .execute_batch(crate::history_merge::DDL)
            .map_err(err)?;
        self.conn
            .execute_batch(crate::history_fn::DDL)
            .map_err(err)?;
        self.conn
            .execute(
                "INSERT INTO meta(key, value) VALUES ('schema', ?1)",
                params![SCHEMA],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn indexed_head(&self) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key='head_sha'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)
    }

    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Raw connection for tests and read-only diagnostics.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}

// -------------------------------------------------------------- update ----

pub struct UpdateOptions {
    pub repo: PathBuf,
    pub db: PathBuf,
    pub rev: String,
    pub max_commits: usize,
    pub generated: Vec<String>,
    /// Merges to reconstruct in this run, newest first; 0 turns it off.
    pub max_merges: usize,
}

impl UpdateOptions {
    pub fn new(repo: &Path) -> UpdateOptions {
        UpdateOptions {
            repo: repo.to_path_buf(),
            db: default_db(repo),
            rev: "HEAD".into(),
            max_commits: DEFAULT_MAX_COMMITS,
            generated: Vec::new(),
            max_merges: crate::history_merge::DEFAULT_MAX_MERGES,
        }
    }
}

struct SeamRow {
    edge: &'static str,
    line: i64,
}

/// The seams of one hunk, in the coordinates of the commit that made it.
fn seams_of(h: &Hunk) -> Vec<SeamRow> {
    if h.new_len == 0 {
        // git reports the surviving line above the gap (0 at the top).
        vec![SeamRow {
            edge: "deletion_point",
            line: h.new_start,
        }]
    } else {
        vec![
            SeamRow {
                edge: "above",
                line: h.new_start - 1,
            },
            SeamRow {
                edge: "below",
                line: h.new_start + h.new_len,
            },
        ]
    }
}

/// Ingest new first-parent commits, then reconstruct merges not seen before.
pub fn update(opts: &UpdateOptions) -> Result<Value> {
    let mut report = update_commits(opts)?;
    let head = report["head"].as_str().unwrap_or_default().to_string();
    let mut store = HistoryStore::open(&opts.db)?;
    report["merges"] =
        crate::history_merge::update_merges(&mut store, &opts.repo, &head, opts.max_merges)?;
    // A shallow boundary looks like a root commit that added every file.
    let shallow = git_text(&opts.repo, &["rev-parse", "--is-shallow-repository"])?;
    report["shallow"] = json!(shallow.trim() == "true");
    if report["shallow"] == true {
        report["warning"] = json!(
            "shallow clone: commits before its boundary are missing and the boundary commit is recorded as adding every line; run `git fetch --unshallow`, delete history.sqlite (this drops captured resolutions) and update again"
        );
    }
    Ok(report)
}

/// What a commit did to the one file whose history is being recorded.
struct Given {
    patches: Vec<FilePatch>,
    generated: HashSet<String>,
}

/// What one pass over a run of commits recorded.
struct Ingested {
    born: Vec<Anchor>,
    ingested: usize,
    present: usize,
    hunks: usize,
    seams: usize,
    skipped: usize,
}

/// Record the hunks and seams of `batch`, oldest first, carrying each new
/// anchor through the commits after it.
fn ingest(
    tx: &rusqlite::Transaction<'_>,
    repo: &Path,
    batch: &[(CommitMeta, Option<Given>)],
    generated_patterns: &[String],
) -> Result<Ingested> {
    let mut born: Vec<Anchor> = Vec::new();
    let (mut ingested, mut present, mut hunk_count, mut seam_count, mut skipped) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut previous_sha: Option<&str> = None;
    for (c, given) in batch {
        let parent = c.parents.first().map(String::as_str);
        // Commits given with their patches are one file's history: those left
        // out do not touch the file, so they cannot move its anchors.
        if given.is_none() && previous_sha.is_some() && previous_sha != parent {
            return Err("first-parent chain is not contiguous; refusing to carry anchors".into());
        }
        previous_sha = Some(&c.sha);
        let patches = match given {
            Some(g) => g.patches.clone(),
            None => diff(repo, parent, &c.sha, true)?,
        };
        carry(&mut born, &patches, &c.sha, true);
        let known: bool = tx
            .query_row(
                "SELECT count(*) FROM commits WHERE sha = ?1",
                params![c.sha],
                |r| r.get::<_, i64>(0),
            )
            .map_err(err)?
            > 0;
        if known {
            present += 1;
            continue;
        }
        ingested += 1;
        tx.execute(
            "INSERT INTO commits(sha, patch_id, parents, committed_at, is_merge, pr_number, facts_state)
             VALUES (?1, NULL, ?2, ?3, ?4, NULL, 'none')",
            params![
                c.sha,
                c.parents.join(" "),
                c.committed_at,
                i64::from(c.parents.len() > 1)
            ],
        )
        .map_err(err)?;
        skipped += patches.iter().filter(|p| p.unsupported).count();
        let touched: Vec<&str> = patches
            .iter()
            .filter(|p| !p.hunks.is_empty())
            .filter_map(|p| p.new_path.as_deref().or(p.old_path.as_deref()))
            .collect();
        let attr = if let Some(g) = given {
            g.generated.clone()
        } else if touched.is_empty() {
            HashSet::new()
        } else {
            linguist_generated(repo, &c.sha, &touched)?
        };
        // Diffs against the empty tree record the parent as the empty string.
        let parent_sha = parent.unwrap_or("");
        for p in &patches {
            let path = p
                .new_path
                .as_deref()
                .or(p.old_path.as_deref())
                .unwrap_or("");
            let generated =
                attr.contains(path) || generated_patterns.iter().any(|g| matches_generated(g, path));
            for h in &p.hunks {
                tx.execute(
                    "INSERT INTO hunks(sha, parent_sha, old_path, new_path, old_start, old_len,
                       new_start, new_len, kind, whitespace_only, generated)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        c.sha,
                        parent_sha,
                        p.old_path,
                        p.new_path,
                        h.old_start,
                        h.old_len,
                        h.new_start,
                        h.new_len,
                        h.kind(),
                        i64::from(h.whitespace_only),
                        i64::from(generated)
                    ],
                )
                .map_err(err)?;
                let hunk_id = tx.last_insert_rowid();
                hunk_count += 1;
                for s in seams_of(h) {
                    tx.execute(
                        "INSERT INTO seams(hunk_id, edge, line) VALUES (?1, ?2, ?3)",
                        params![hunk_id, s.edge, s.line],
                    )
                    .map_err(err)?;
                    seam_count += 1;
                    let seam_id = tx.last_insert_rowid();
                    born.push(match p.new_path.as_ref() {
                        Some(np) => Anchor {
                            seam_id,
                            path: Some(np.clone()),
                            line: Some(s.line),
                            state: "tracked",
                            certainty: "EXACT",
                            lost_at: None,
                        },
                        // A whole-file deletion has no surviving neighbours.
                        None => Anchor {
                            seam_id,
                            path: p.old_path.clone(),
                            line: None,
                            state: "lost",
                            certainty: "EXACT",
                            lost_at: Some(c.sha.clone()),
                        },
                    });
                }
            }
        }
    }
    Ok(Ingested {
        born,
        ingested,
        present,
        hunks: hunk_count,
        seams: seam_count,
        skipped,
    })
}

/// Store anchors expressed in the coordinates of `head`, and index `head`.
fn store_anchors<'a>(
    tx: &rusqlite::Transaction<'_>,
    head: &str,
    anchors: impl Iterator<Item = &'a Anchor>,
) -> Result<()> {
    tx.execute(
        "UPDATE anchors SET head_sha = ?1 WHERE state = 'lost'",
        params![head],
    )
    .map_err(err)?;
    for a in anchors {
        tx.execute(
            "INSERT INTO anchors(seam_id, head_sha, path, line, state, certainty, lost_at_sha)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(seam_id) DO UPDATE SET head_sha=excluded.head_sha, path=excluded.path,
               line=excluded.line, state=excluded.state, certainty=excluded.certainty,
               lost_at_sha=excluded.lost_at_sha",
            params![
                a.seam_id,
                head,
                a.path,
                a.line,
                a.state,
                a.certainty,
                a.lost_at
            ],
        )
        .map_err(err)?;
    }
    tx.execute(
        "INSERT INTO meta(key, value) VALUES ('head_sha', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![head],
    )
    .map_err(err)?;
    Ok(())
}

/// Which files are generated depends on the `.gitattributes` of each commit.
/// Commits with no change to any such file between them get the same number,
/// so the answer for a path can be reused.
pub(crate) fn attribute_eras(repo: &Path, head: &str, chain: &[&str]) -> Result<HashMap<String, usize>> {
    let out = git_text(
        repo,
        &["rev-list", "--first-parent", head, "--", ":(top,glob)**/.gitattributes"],
    )?;
    let changed: HashSet<&str> = out.lines().collect();
    let mut era = 0;
    let mut eras = HashMap::with_capacity(chain.len());
    for c in chain {
        eras.insert((*c).to_string(), era);
        era += usize::from(changed.contains(c));
    }
    Ok(eras)
}

/// The first-parent history of the file at `path` in `head`, oldest first,
/// through renames, back to where it was created or copied. `base` and what
/// it contains are left out.
fn file_history(
    repo: &Path,
    head: &str,
    path: &str,
    base: Option<&str>,
    eras: &HashMap<String, usize>,
) -> Result<Vec<(CommitMeta, Option<Given>)>> {
    let mut out = Vec::new();
    let mut known: HashMap<(usize, String), HashSet<String>> = HashMap::new();
    let (mut tip, mut path) = (head.to_string(), path.to_string());
    'renamed: loop {
        let spec = format!(":(top,literal){path}");
        let (mut commits, _) =
            first_parent_commits(repo, &tip, base, MAX_COMMITS_LIMIT, Some(&spec))?;
        commits.reverse();
        let mut patches = Vec::with_capacity(commits.len());
        // In parts, so a long history stays within the output limit.
        for part in commits.chunks(DIFF_CHUNK) {
            patches.extend(path_diffs(repo, part, &path)?);
        }
        for (c, patch) in commits.into_iter().zip(patches) {
            let parent = c.parents.first().cloned();
            let named = |ps: Vec<FilePatch>| {
                ps.into_iter().find(|p| {
                    p.new_path.as_deref().or(p.old_path.as_deref()) == Some(path.as_str())
                })
            };
            let mut patch = named(patch);
            // Limited to one path, a rename or copy looks like a new file.
            if patch.as_ref().is_some_and(|p| p.status == 'A') {
                patch = named(diff(repo, parent.as_deref(), &c.sha, true)?);
            }
            let Some(p) = patch else { continue };
            if p.status == 'D' {
                break 'renamed;
            }
            let era = *eras.get(&c.sha).ok_or("commit outside the history asked for")?;
            let generated = match known.entry((era, path.clone())) {
                Entry::Occupied(e) => e.get().clone(),
                Entry::Vacant(e) => e
                    .insert(linguist_generated(repo, &c.sha, &[&path])?)
                    .clone(),
            };
            let (status, from) = (p.status, p.old_path.clone());
            out.push((
                c,
                Some(Given {
                    patches: vec![p],
                    generated,
                }),
            ));
            match (status, from, parent) {
                ('R', Some(from), Some(parent)) => {
                    (tip, path) = (parent, from);
                    continue 'renamed;
                }
                ('A' | 'C' | 'R', ..) => break 'renamed,
                _ => {}
            }
        }
        break;
    }
    out.reverse();
    Ok(out)
}

/// A store in memory holding only the history of one file. `suspects` by
/// proximity answers for that file as the full store would.
pub(crate) fn file_store(
    repo: &Path,
    head: &str,
    path: &str,
    base: Option<&str>,
    eras: &HashMap<String, usize>,
) -> Result<HistoryStore> {
    let batch = file_history(repo, head, path, base, eras)?;
    let mut store = HistoryStore {
        conn: Connection::open_in_memory().map_err(err)?,
    };
    store.check_schema(true)?;
    let tx = store.conn.transaction().map_err(err)?;
    let n = ingest(&tx, repo, &batch, &[])?;
    store_anchors(&tx, head, n.born.iter())?;
    tx.commit().map_err(err)?;
    Ok(store)
}

fn update_commits(opts: &UpdateOptions) -> Result<Value> {
    if opts.max_commits == 0 || opts.max_commits > MAX_COMMITS_LIMIT {
        return Err(format!("max commits must be in 1..={MAX_COMMITS_LIMIT}"));
    }
    if let Some(p) = opts.generated.iter().find(|p| !valid_pattern(p)) {
        return Err(format!("invalid generated pattern {p:?}"));
    }
    let head = resolve_commit(&opts.repo, &opts.rev)?;
    let mut store = HistoryStore::open(&opts.db)?;
    let previous = store.indexed_head()?;
    if previous.as_deref() == Some(head.as_str()) {
        return Ok(json!({
            "schema": SCHEMA, "head": head, "previous_head": previous,
            "up_to_date": true, "commits_ingested": 0,
        }));
    }
    let old = match previous.as_deref() {
        Some(o) if commit_exists(&opts.repo, o)? => Some(o),
        _ => None,
    };
    let (batch, truncated) = first_parent_commits(&opts.repo, &head, old, opts.max_commits, None)?;

    let tx = store.conn.transaction().map_err(err)?;
    // Existing anchors: one diff from the old indexed HEAD to the new one.
    let mut existing: Vec<Anchor> = {
        let mut st = tx
            .prepare(
                "SELECT seam_id, path, line, state, certainty, lost_at_sha FROM anchors WHERE state <> 'lost'",
            )
            .map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok(Anchor {
                    seam_id: r.get(0)?,
                    path: r.get(1)?,
                    line: r.get(2)?,
                    state: state_name(&r.get::<_, String>(3)?),
                    certainty: if r.get::<_, String>(4)? == "EXACT" {
                        "EXACT"
                    } else {
                        "MAY"
                    },
                    lost_at: r.get(5)?,
                })
            })
            .map_err(err)?;
        rows.collect::<std::result::Result<_, _>>().map_err(err)?
    };
    let carry_mode = match (previous.as_deref(), old) {
        (None, _) => "none",
        (Some(_), Some(o)) => {
            let span = diff(&opts.repo, Some(o), &head, false)?;
            let single =
                batch.len() == 1 && batch[0].parents.first().map(String::as_str) == Some(o);
            carry(&mut existing, &span, &head, single);
            if single {
                "single_commit"
            } else {
                "span"
            }
        }
        (Some(_), None) => {
            // The old indexed HEAD is gone (history rewritten and pruned):
            // nothing can carry its anchors, so they are lost, not guessed.
            for a in &mut existing {
                a.line = None;
                a.state = "lost";
                a.lost_at = Some(head.clone());
            }
            "old_head_missing"
        }
    };

    let batch: Vec<_> = batch.into_iter().map(|c| (c, None)).collect();
    let n = ingest(&tx, &opts.repo, &batch, &opts.generated)?;
    store_anchors(&tx, &head, existing.iter().chain(n.born.iter()))?;
    let mut states = BTreeMap::new();
    {
        let mut st = tx
            .prepare("SELECT state, count(*) FROM anchors GROUP BY state")
            .map_err(err)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(err)?;
        for r in rows {
            let (k, v) = r.map_err(err)?;
            states.insert(k, v);
        }
    }
    tx.commit().map_err(err)?;
    Ok(json!({
        "schema": SCHEMA,
        "head": head,
        "previous_head": previous,
        "up_to_date": false,
        "carry": carry_mode,
        "commits_ingested": n.ingested,
        "commits_already_present": n.present,
        "hunks": n.hunks,
        "seams": n.seams,
        "unsupported_paths_skipped": n.skipped,
        "anchors": states,
        "truncated": truncated,
        "max_commits": opts.max_commits,
    }))
}

// ------------------------------------------------------------- queries ----

/// `path:LINE`.
pub fn parse_loc(loc: &str) -> Result<(String, i64)> {
    let (path, line) = loc.rsplit_once(':').ok_or("expected LOC as PATH:LINE")?;
    let line = line
        .parse::<i64>()
        .ok()
        .filter(|l| *l >= 1)
        .ok_or("LOC line must be a positive integer")?;
    check_path(path)?;
    Ok((path.to_string(), line))
}

/// `path` or `path:A-B`.
pub fn parse_range(spec: &str) -> Result<(String, Option<(i64, i64)>)> {
    if let Some((path, range)) = spec.rsplit_once(':') {
        if let Some((a, b)) = range.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.parse::<i64>(), b.parse::<i64>()) {
                if a < 0 || b < a {
                    return Err("range must be A-B with 0 <= A <= B".into());
                }
                check_path(path)?;
                return Ok((path.to_string(), Some((a, b))));
            }
        }
    }
    check_path(spec)?;
    Ok((spec.to_string(), None))
}

pub(crate) fn check_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.len() > 4096
        || path.starts_with('/')
        || path.starts_with('-')
        || path.chars().any(|c| c.is_control())
        || path
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return Err(format!("invalid repository path {path:?}"));
    }
    Ok(())
}

pub struct SuspectsQuery {
    pub path: String,
    pub line: i64,
    pub radius: i64,
    pub limit: usize,
    /// Restrict to these commits (from `--since REF`), with the label used.
    pub since: Option<(String, HashSet<String>)>,
}

/// Which ranked list a reason feeds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Seams and recorded resolutions, by distance.
    Seam,
    /// The commit that last wrote a nearby line.
    Blame,
    /// Functions, from `hist facts`.
    Structural,
}

/// Standard reciprocal-rank constant and scale, as in `jev`.
const RRF_K: i64 = 60;
const RRF_SCALE: i64 = 1_000_000;

/// Reciprocal-rank fusion: points for each commit by its place in each list.
fn fuse(lists: &[&[String]]) -> HashMap<String, i64> {
    let mut points = HashMap::new();
    for list in lists {
        for (i, sha) in list.iter().enumerate() {
            *points.entry(sha.clone()).or_insert(0) += RRF_SCALE / (RRF_K + 1 + i as i64);
        }
    }
    points
}

struct Reason {
    sha: String,
    committed_at: i64,
    is_merge: bool,
    kind: Kind,
    base: i64,
    terms: Value,
    json: Value,
}

fn hunk_json(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(at)?,
        "parent_sha": r.get::<_, String>(at + 1)?,
        "old_path": r.get::<_, Option<String>>(at + 2)?,
        "new_path": r.get::<_, Option<String>>(at + 3)?,
        "old_start": r.get::<_, i64>(at + 4)?,
        "old_len": r.get::<_, i64>(at + 5)?,
        "new_start": r.get::<_, i64>(at + 6)?,
        "new_len": r.get::<_, i64>(at + 7)?,
        "kind": r.get::<_, String>(at + 8)?,
        "whitespace_only": r.get::<_, i64>(at + 9)? == 1,
        "generated": r.get::<_, i64>(at + 10)? == 1,
    }))
}

const HUNK_COLS: &str = "h.id, h.parent_sha, h.old_path, h.new_path, h.old_start, h.old_len,
  h.new_start, h.new_len, h.kind, h.whitespace_only, h.generated";

fn flag_terms(hunk: &Value) -> (i64, i64) {
    (
        if hunk["whitespace_only"] == true {
            W_WHITESPACE_ONLY
        } else {
            0
        },
        if hunk["generated"] == true {
            W_GENERATED
        } else {
            0
        },
    )
}

fn lost_in_path(store: &HistoryStore, path: &str) -> Result<i64> {
    store
        .conn
        .query_row(
            "SELECT count(*) FROM anchors WHERE state = 'lost' AND path = ?1",
            params![path],
            |r| r.get(0),
        )
        .map_err(err)
}

/// Suspects for `path:line` at the indexed HEAD from the store alone, without
/// the channels that need the repository.
pub fn suspects(store: &HistoryStore, q: &SuspectsQuery) -> Result<Value> {
    rank(store, q, None, None)
}

/// The first-parent commit `git blame` names for each line of a file.
/// `ignore_space` looks past commits that only changed whitespace.
pub(crate) fn blame(
    repo: &Path,
    head: &str,
    path: &str,
    ignore_space: bool,
) -> Result<Vec<String>> {
    let mut args = vec!["blame", "--porcelain", "--first-parent"];
    if ignore_space {
        args.push("-w");
    }
    args.extend([head, "--", path]);
    let out = git_bytes(repo, &args)?;
    let mut lines = Vec::new();
    let mut current = None;
    for l in out.split(|b| *b == b'\n') {
        if l.first() == Some(&b'\t') {
            lines.push(current.take().ok_or("malformed blame output")?);
        } else if current.is_none() {
            let sha = l
                .split(|b| *b == b' ')
                .next()
                .and_then(|w| std::str::from_utf8(w).ok())
                .unwrap_or("");
            if crate::pr::valid_oid(sha) {
                current = Some(sha.to_string());
            }
        }
    }
    Ok(lines)
}

/// Distinct commits by how close to `line` blame last saw them, with that
/// distance. Of two lines equally close, the one below goes first.
pub(crate) fn nearest_blame(blame: &[String], line: i64) -> Vec<(&str, i64)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for d in 0..=blame.len() as i64 {
        for l in [line + d, line - d] {
            if let Some(c) = usize::try_from(l - 1).ok().and_then(|i| blame.get(i)) {
                if seen.insert(c.as_str()) {
                    out.push((c.as_str(), d));
                }
            }
        }
    }
    out
}

/// Commits that changed more than layout in `path`, newest first.
fn recent(store: &HistoryStore, path: &str) -> Result<Vec<String>> {
    let mut st = store
        .conn
        .prepare(
            "SELECT sha FROM commits WHERE sha IN (
               SELECT h.sha FROM anchors a JOIN seams s ON s.id = a.seam_id
               JOIN hunks h ON h.id = s.hunk_id
               WHERE a.path = ?1 AND h.whitespace_only = 0 AND h.generated = 0)
             ORDER BY rowid DESC",
        )
        .map_err(err)?;
    let rows = st.query_map(params![path], |r| r.get(0)).map_err(err)?;
    rows.collect::<std::result::Result<_, _>>().map_err(err)
}

/// Weight of what a resolution did, on top of its distance (placeholders,
/// like the weights above). Keeping one side is the least suspicious.
fn resolution_weight(outcome: &str, outside: bool) -> i64 {
    match outcome {
        "edited" | "markers_committed" => 4,
        "rewritten" | "dropped" => 3,
        "base" => 2,
        "both" => 1,
        _ if outside => 3,
        _ => 0,
    }
}

/// `repo` enables the resolution and function channels, which need git;
/// `blamed` is [`blame`] of the file at the indexed HEAD.
pub(crate) fn rank(
    store: &HistoryStore,
    q: &SuspectsQuery,
    repo: Option<&Path>,
    blamed: Option<&[String]>,
) -> Result<Value> {
    if !(0..=MAX_RADIUS).contains(&q.radius) {
        return Err(format!("radius must be in 0..={MAX_RADIUS}"));
    }
    if q.limit == 0 || q.limit > MAX_SUSPECTS_LIMIT {
        return Err(format!("limit must be in 1..={MAX_SUSPECTS_LIMIT}"));
    }
    let head = store.indexed_head()?;
    let mut reasons: Vec<Reason> = Vec::new();
    let allowed = |sha: &str| q.since.as_ref().is_none_or(|(_, s)| s.contains(sha));

    // Seams anchored within `radius` lines. A deletion point at line L is
    // the gap between L and L + 1.
    let sql = format!(
        "SELECT a.line, a.state, a.certainty, s.edge, s.line, h.sha, c.committed_at, c.is_merge, {HUNK_COLS}
         FROM anchors a JOIN seams s ON s.id = a.seam_id JOIN hunks h ON h.id = s.hunk_id
         JOIN commits c ON c.sha = h.sha
         WHERE a.path = ?1 AND a.line IS NOT NULL AND a.line BETWEEN ?2 AND ?3"
    );
    let mut st = store.conn.prepare(&sql).map_err(err)?;
    let rows = st
        .query_map(
            params![q.path, q.line - q.radius - 1, q.line + q.radius],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)? == 1,
                    hunk_json(r, 8)?,
                ))
            },
        )
        .map_err(err)?;
    for row in rows {
        let (line, state, certainty, edge, seam_line, sha, at, merge, hunk) = row.map_err(err)?;
        if !allowed(&sha) {
            continue;
        }
        let distance = if edge == "deletion_point" {
            if q.line <= line {
                line - q.line
            } else {
                (q.line - line - 1).max(0)
            }
        } else {
            (line - q.line).abs()
        };
        if distance > q.radius {
            continue;
        }
        let proximity = W_PROXIMITY * (q.radius + 1 - distance);
        let edge_w = match edge.as_str() {
            "deletion_point" => W_EDGE_DELETION_POINT,
            "below" => W_EDGE_BELOW,
            _ => W_EDGE_ABOVE,
        };
        let (ws, generated) = flag_terms(&hunk);
        reasons.push(Reason {
            sha: sha.clone(),
            committed_at: at,
            is_merge: merge,
            kind: Kind::Seam,
            base: proximity + edge_w + ws + generated,
            terms: json!({"proximity": proximity, "edge": edge_w, "whitespace_only": ws, "generated": generated}),
            json: json!({
                "channel": "proximity", "edge": edge, "distance": distance,
                "anchor_line": line, "seam_line_at_commit": seam_line,
                "anchor_state": state, "hunk": hunk,
                "basis": "derived", "certainty": certainty,
            }),
        });
    }
    drop(st);

    // Regions a commit edited that still enclose the line: the hunk's
    // `above` and `below` anchors both survive on either side of it.
    let sql = format!(
        "SELECT aa.line, ab.line, aa.certainty, ab.certainty, h.sha, c.committed_at, c.is_merge, {HUNK_COLS}
         FROM anchors aa JOIN seams sa ON sa.id = aa.seam_id AND sa.edge = 'above'
         JOIN seams sb ON sb.hunk_id = sa.hunk_id AND sb.edge = 'below'
         JOIN anchors ab ON ab.seam_id = sb.id
         JOIN hunks h ON h.id = sa.hunk_id JOIN commits c ON c.sha = h.sha
         WHERE aa.path = ?1 AND ab.path = ?1 AND aa.line < ?2 AND ab.line > ?2"
    );
    let mut st = store.conn.prepare(&sql).map_err(err)?;
    let rows = st
        .query_map(params![q.path, q.line], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)? == 1,
                hunk_json(r, 7)?,
            ))
        })
        .map_err(err)?;
    for row in rows {
        let (above, below, _, _, sha, at, merge, hunk) = row.map_err(err)?;
        if !allowed(&sha) {
            continue;
        }
        let (ws, generated) = flag_terms(&hunk);
        // The commit wrote the block the line is in: as near as it gets.
        let inside = W_PROXIMITY * (q.radius + 1);
        reasons.push(Reason {
            sha,
            committed_at: at,
            is_merge: merge,
            kind: Kind::Seam,
            base: inside + ws + generated,
            terms: json!({"inside": inside, "whitespace_only": ws, "generated": generated}),
            json: json!({
                "channel": "proximity", "edge": "inside", "distance": 0,
                "region": {"above": above, "below": below}, "hunk": hunk,
                // Lines inside the region may have been rewritten since.
                "basis": "derived", "certainty": "MAY",
            }),
        });
    }
    drop(st);

    let mut resolution_state = "unavailable: needs the repository";
    if let (Some(repo), Some(h)) = (repo, head.as_deref()) {
        let (found, partial) =
            crate::history_merge::near(store, repo, h, &q.path, q.line, q.radius)?;
        resolution_state = if partial {
            "partial: only the newest commits with recorded resolutions of this file"
        } else {
            "used"
        };
        for n in found.into_iter().filter(|n| allowed(&n.sha)) {
            let mut json = n.json;
            json["channel"] = json!("resolution");
            json["distance"] = json!(n.distance);
            // A side discarded for the whole file is near every line of it.
            let proximity = n
                .distance
                .map_or(0, |d| W_PROXIMITY * (q.radius + 1 - d));
            let weight = resolution_weight(&n.outcome, n.outside);
            reasons.push(Reason {
                sha: n.sha,
                committed_at: n.committed_at,
                is_merge: n.is_merge,
                kind: Kind::Seam,
                base: proximity + weight,
                terms: json!({"proximity": proximity, "resolution": weight}),
                json,
            });
        }
    }

    let mut gaps = vec![json!(
        "lines refer to the indexed HEAD, not to uncommitted edits"
    )];
    // What is closest to the line: blame for the lines that exist, deletion
    // points for those that no longer do, which blame cannot name. At the
    // same distance the deletion goes first, and the newest of several.
    let mut closest: Vec<(i64, i64, i64, String)> = reasons
        .iter()
        .filter(|r| {
            r.json["edge"] == "deletion_point"
                && r.json["hunk"]["whitespace_only"] == false
                && r.json["hunk"]["generated"] == false
        })
        .filter_map(|r| {
            let d = r.json["distance"].as_i64()?;
            Some((d, -1, -r.committed_at, r.sha.clone()))
        })
        .collect();
    let mut blame_state = "unavailable: needs the repository and a file git can blame";
    if let Some(blamed) = blamed {
        blame_state = "used";
        let mut st = store
            .conn
            .prepare("SELECT committed_at, is_merge FROM commits WHERE sha = ?1")
            .map_err(err)?;
        for (sha, distance) in nearest_blame(blamed, q.line) {
            if !allowed(sha) {
                continue;
            }
            let known = st
                .query_row(params![sha], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? == 1))
                })
                .optional()
                .map_err(err)?;
            let Some((committed_at, is_merge)) = known else {
                blame_state = "partial: some lines are older than the indexed history";
                continue;
            };
            closest.push((distance, closest.len() as i64, 0, sha.to_string()));
            reasons.push(Reason {
                sha: sha.to_string(),
                committed_at,
                is_merge,
                kind: Kind::Blame,
                base: 0,
                terms: json!({}),
                json: json!({
                    "channel": "blame", "distance": distance,
                    "basis": "derived", "certainty": "EXACT",
                }),
            });
        }
    }
    closest.sort();
    let mut seen = HashSet::new();
    let nearest: Vec<String> = closest
        .into_iter()
        .map(|(.., sha)| sha)
        .filter(|sha| seen.insert(sha.clone()))
        .collect();
    let mut function = Value::Null;
    let (mut same_entity, mut upstream) = (
        "unavailable: needs the repository".to_string(),
        "unavailable: needs the repository".to_string(),
    );
    if let (Some(repo), Some(h)) = (repo, head.as_deref()) {
        let c = crate::history_fn::channels(store, repo, h, &q.path, q.line)?;
        (same_entity, upstream, function) = (c.same_entity, c.upstream, c.function);
        gaps.extend(c.gaps);
        for f in c.found.into_iter().filter(|f| allowed(&f.sha)) {
            reasons.push(Reason {
                sha: f.sha,
                committed_at: f.committed_at,
                is_merge: f.is_merge,
                kind: Kind::Structural,
                base: f.base,
                terms: f.terms,
                json: f.json,
            });
        }
    }
    if function.is_null() {
        gaps.insert(
            0,
            json!("text-only ranking: no function facts for this line (see channels)"),
        );
    }

    let mut by: BTreeMap<String, Vec<Reason>> = BTreeMap::new();
    for r in reasons {
        by.entry(r.sha.clone()).or_default().push(r);
    }
    for rs in by.values_mut() {
        // Distance and function reasons first, strongest first.
        rs.sort_by_key(|r| (r.kind == Kind::Blame, std::cmp::Reverse(r.base)));
    }
    // One list per kind: the best reason decides, further ones add little.
    let listed = |kind: Kind| -> Vec<String> {
        let mut l: Vec<(i64, i64, &String)> = by
            .iter()
            .filter_map(|(sha, rs)| {
                let mut of_kind = rs.iter().filter(|r| r.kind == kind);
                let best = of_kind.next()?;
                let extra = (of_kind.count() as i64).min(MAX_ADDITIONAL_REASONS);
                Some((best.base + extra * W_ADDITIONAL_REASON, best.committed_at, sha))
            })
            .collect();
        l.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
        l.into_iter().map(|(_, _, sha)| sha.clone()).collect()
    };
    let (seams, structural) = (listed(Kind::Seam), listed(Kind::Structural));
    // How recently a commit changed the file orders commits already found
    // near the line; it does not bring in others.
    let near: HashSet<&String> = seams.iter().chain(&nearest).collect();
    let recency: Vec<String> = recent(store, &q.path)?
        .into_iter()
        .filter(|c| near.contains(c))
        .collect();
    let points = fuse(&[&seams, &nearest, &recency]);
    let mut text: Vec<String> = points.keys().cloned().collect();
    let at = |sha: &String| by[sha][0].committed_at;
    text.sort_by(|a, b| {
        points[b]
            .cmp(&points[a])
            .then(at(b).cmp(&at(a)))
            .then(a.cmp(b))
    });
    // Being near in text and being related by code are separate evidence and
    // count the same, so a change in a called function is not buried under
    // every commit that touched this file.
    let scores = fuse(&[&text, &structural]);
    let place = |l: &[String], sha: &String| l.iter().position(|c| c == sha).map(|i| i + 1);

    let mut out: Vec<(i64, i64, String, Value)> = Vec::new();
    for (sha, rs) in &by {
        let best = &rs[0];
        let mut terms = json!({});
        for kind in [Kind::Seam, Kind::Structural] {
            let first = rs.iter().find(|r| r.kind == kind);
            if let Some(o) = first.and_then(|r| r.terms.as_object()) {
                for (k, v) in o {
                    terms[k] = v.clone();
                }
            }
        }
        let score = scores[sha];
        let mut gaps = Vec::new();
        // Resolution detail only; the proximity hunks stay under `reasons`.
        let resolution: Vec<Value> = rs
            .iter()
            .filter(|r| r.json["channel"] == "resolution")
            .map(|r| r.json["outcome"].clone())
            .collect();
        if best.is_merge && resolution.is_empty() {
            gaps.push(json!(
                "merge commit: hunks are its first-parent diff; no recorded resolution near this line"
            ));
        }
        out.push((
            score,
            best.committed_at,
            sha.clone(),
            json!({
                "sha": sha,
                "score": score,
                "score_terms": terms,
                "ranks": {
                    "seams": place(&seams, sha), "nearest": place(&nearest, sha),
                    "recency": place(&recency, sha), "text": place(&text, sha),
                    "functions": place(&structural, sha),
                },
                "committed_at": best.committed_at,
                "is_merge": best.is_merge,
                "reasons": rs.iter().take(MAX_LISTED_REASONS).map(|r| r.json.clone()).collect::<Vec<_>>(),
                "reasons_total": rs.len(),
                "merge_resolution": if resolution.is_empty() { Value::Null } else { json!(resolution) },
                "gaps": gaps,
            }),
        ));
    }
    // Score, then recency as a tiebreaker only, then sha for determinism.
    out.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    let candidates = out.len();
    let suspects: Vec<Value> = out
        .into_iter()
        .take(q.limit)
        .enumerate()
        .map(|(i, (_, _, _, mut v))| {
            v["rank"] = json!(i + 1);
            v
        })
        .collect();
    Ok(json!({
        "query": "hist suspects",
        "loc": {"path": q.path, "line": q.line},
        "radius": q.radius,
        "limit": q.limit,
        "since": q.since.as_ref().map(|(label, _)| label),
        "indexed_head": head,
        "channels": {
            "proximity": "used",
            "blame": blame_state,
            "resolution": resolution_state,
            "same_entity": same_entity,
            "upstream": upstream,
        },
        "function": function,
        "ranking": "reciprocal-rank fusion (docs/CHANGE_HISTORY_RFC.md#ranking); measured for text channels only, not for resolutions or functions",
        "candidates": candidates,
        "truncated": candidates > q.limit,
        "suspects": suspects,
        "lost_anchors_in_path": lost_in_path(store, &q.path)?,
        "gaps": gaps,
    }))
}

/// Seams currently anchored in `path` (optionally lines `A..=B`).
pub fn seams(
    store: &HistoryStore,
    path: &str,
    range: Option<(i64, i64)>,
    limit: usize,
) -> Result<Value> {
    if limit == 0 || limit > MAX_SEAMS_LIMIT {
        return Err(format!("limit must be in 1..={MAX_SEAMS_LIMIT}"));
    }
    let (lo, hi) = range.unwrap_or((0, i64::MAX));
    let sql = format!(
        "SELECT a.line, a.state, a.certainty, s.edge, s.line, h.sha, c.committed_at, {HUNK_COLS}
         FROM anchors a JOIN seams s ON s.id = a.seam_id JOIN hunks h ON h.id = s.hunk_id
         JOIN commits c ON c.sha = h.sha
         WHERE a.path = ?1 AND a.line IS NOT NULL AND a.line BETWEEN ?2 AND ?3
         ORDER BY a.line, c.committed_at DESC, s.id
         LIMIT ?4"
    );
    let mut st = store.conn.prepare(&sql).map_err(err)?;
    let rows = st
        .query_map(params![path, lo, hi, limit as i64 + 1], |r| {
            Ok(json!({
                "line": r.get::<_, i64>(0)?,
                "anchor_state": r.get::<_, String>(1)?,
                "certainty": r.get::<_, String>(2)?,
                "edge": r.get::<_, String>(3)?,
                "seam_line_at_commit": r.get::<_, i64>(4)?,
                "sha": r.get::<_, String>(5)?,
                "committed_at": r.get::<_, i64>(6)?,
                "hunk": hunk_json(r, 7)?,
                "basis": "derived",
            }))
        })
        .map_err(err)?;
    let mut items = rows
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    let truncated = items.len() > limit;
    items.truncate(limit);
    Ok(json!({
        "query": "hist seams",
        "path": path,
        "range": range.map(|(a, b)| json!([a, b])),
        "indexed_head": store.indexed_head()?,
        "seams": items,
        "truncated": truncated,
        "lost_anchors_in_path": lost_in_path(store, path)?,
    }))
}

// ------------------------------------------------- repository wrappers ----

/// Compare the indexed HEAD with the repository's current HEAD.
pub(crate) fn annotate_staleness(repo: &Path, v: &mut Value) {
    let current = resolve_commit(repo, "HEAD").ok();
    let indexed = v["indexed_head"].as_str().map(str::to_string);
    v["repo_head"] = json!(current);
    v["stale"] = match (&current, &indexed) {
        (Some(c), Some(i)) => json!(c != i),
        _ => Value::Null,
    };
    if v["stale"] == true {
        if let Some(g) = v["gaps"].as_array_mut() {
            g.push(json!(
                "repository HEAD moved since the last `hist update`; line numbers refer to the indexed HEAD"
            ));
        }
    }
}

pub struct SuspectsRequest<'a> {
    pub repo: &'a Path,
    pub db: &'a Path,
    pub loc: &'a str,
    pub radius: i64,
    pub limit: usize,
    pub since: Option<&'a str>,
}

pub fn suspects_in_repo(r: &SuspectsRequest<'_>) -> Result<Value> {
    let (path, line) = parse_loc(r.loc)?;
    let store = HistoryStore::open_readonly(r.db)?;
    let since = match r.since {
        None => None,
        Some(rev) => {
            let base = resolve_commit(r.repo, rev)?;
            let head = store
                .indexed_head()?
                .ok_or("history store has no indexed HEAD")?;
            let out = git_text(
                r.repo,
                // Not first-parent: resolutions also sit on merged branches.
                &["rev-list", &head, "--not", &base],
            )?;
            let set: HashSet<String> = out
                .lines()
                .filter(|l| crate::pr::valid_oid(l))
                .map(str::to_string)
                .collect();
            Some((rev.to_string(), set))
        }
    };
    // A path that is not a text file at the indexed HEAD has nothing to blame.
    let blamed = store
        .indexed_head()?
        .and_then(|h| blame(r.repo, &h, &path, true).ok());
    let mut v = rank(
        &store,
        &SuspectsQuery {
            path,
            line,
            radius: r.radius,
            limit: r.limit,
            since,
        },
        Some(r.repo),
        blamed.as_deref(),
    )?;
    annotate_staleness(r.repo, &mut v);
    Ok(v)
}

pub fn seams_in_repo(repo: &Path, db: &Path, spec: &str, limit: usize) -> Result<Value> {
    let (path, range) = parse_range(spec)?;
    let store = HistoryStore::open_readonly(db)?;
    let mut v = seams(&store, &path, range, limit)?;
    v["gaps"] = json!([]);
    annotate_staleness(repo, &mut v);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_git_output_is_refused_with_its_own_reason() {
        use crate::process::Capture;
        assert!(refuse_partial("log", &Capture::Complete).is_ok());
        let large = refuse_partial("log", &Capture::TooLarge { limit: 64 }).unwrap_err();
        let late = refuse_partial(
            "log",
            &Capture::Late {
                waited: std::time::Duration::from_secs(10),
            },
        )
        .unwrap_err();
        assert!(large.starts_with("git log output exceeded 64 bytes;"), "{large}");
        assert!(
            late.starts_with("git log output was still incomplete 10.0s after"),
            "{late}"
        );
        assert!(!late.contains("exceeded"), "{late}");
        for e in [large, late] {
            assert!(e.contains("history update refused"), "{e}");
        }
    }

    fn h(os: i64, ol: i64, ns: i64, nl: i64) -> Hunk {
        Hunk {
            old_start: os,
            old_len: ol,
            new_start: ns,
            new_len: nl,
            whitespace_only: false,
        }
    }

    #[test]
    fn map_line_above_below_inside() {
        // Lines 5..=6 replaced by three lines.
        let hs = [h(5, 2, 5, 3)];
        assert_eq!(map_line(&hs, 4), Some(4));
        assert_eq!(map_line(&hs, 5), None);
        assert_eq!(map_line(&hs, 6), None);
        assert_eq!(map_line(&hs, 7), Some(8));
        // Two lines inserted after line 3, one deleted at line 10.
        let hs = [h(3, 0, 4, 2), h(10, 1, 11, 0)];
        assert_eq!(map_line(&hs, 0), Some(0));
        assert_eq!(map_line(&hs, 3), Some(3));
        assert_eq!(map_line(&hs, 4), Some(6));
        assert_eq!(map_line(&hs, 10), None);
        assert_eq!(map_line(&hs, 11), Some(12));
        // Insertion at the top of the file.
        assert_eq!(map_line(&[h(0, 0, 1, 2)], 0), Some(0));
        assert_eq!(map_line(&[h(0, 0, 1, 2)], 1), Some(3));
    }

    #[test]
    fn hunk_headers() {
        assert_eq!(parse_hunk_header("@@ -2 +2 @@ a"), Some((2, 1, 2, 1)));
        assert_eq!(parse_hunk_header("@@ -4 +3,0 @@"), Some((4, 1, 3, 0)));
        assert_eq!(parse_hunk_header("@@ -0,0 +1,4 @@"), Some((0, 0, 1, 4)));
        assert_eq!(parse_hunk_header("@@ -0,0 +0,0 @@"), None);
        assert_eq!(parse_hunk_header("@@ -x +1 @@"), None);
    }

    #[test]
    fn parse_raw_and_patch() {
        let out = b":100644 100644 aaaaaaa bbbbbbb M\0f.txt\0:100644 100644 ccccccc ddddddd R100\0old name\0new\0\0\
diff --git a/f.txt b/f.txt\nindex a..b 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -2 +2 @@\n-  x\n+x\n@@ -4 +3,0 @@\n--- not a header\n\
diff --git a/old name b/new\nsimilarity index 100%\nrename from old name\nrename to new\n";
        let fs = parse_diff(out).unwrap();
        assert_eq!(fs.len(), 2);
        assert_eq!(
            fs[0].hunks,
            vec![
                Hunk {
                    old_start: 2,
                    old_len: 1,
                    new_start: 2,
                    new_len: 1,
                    whitespace_only: true
                },
                Hunk {
                    old_start: 4,
                    old_len: 1,
                    new_start: 3,
                    new_len: 0,
                    whitespace_only: false
                },
            ]
        );
        assert_eq!(fs[1].old_path.as_deref(), Some("old name"));
        assert_eq!(fs[1].new_path.as_deref(), Some("new"));
        assert!(fs[1].hunks.is_empty());
        assert!(parse_diff(b":100644 100644 a b M\0f\0\0").is_err());
        assert!(parse_diff(b"").unwrap().is_empty());
    }

    #[test]
    fn locations_and_patterns() {
        assert_eq!(
            parse_loc("src/a.atto:12").unwrap(),
            ("src/a.atto".into(), 12)
        );
        assert!(parse_loc("src/a.atto:0").is_err());
        assert!(parse_loc("../a:1").is_err());
        assert!(parse_loc("/abs:1").is_err());
        assert_eq!(
            parse_range("a/b.atto:3-9").unwrap(),
            ("a/b.atto".into(), Some((3, 9)))
        );
        assert_eq!(parse_range("a/b.atto").unwrap(), ("a/b.atto".into(), None));
        assert!(parse_range("a:9-3").is_err());
        assert!(matches_generated("gen/", "gen/x.atto"));
        assert!(!matches_generated("gen/", "src/gen.atto"));
        assert!(matches_generated("*.lock", "Cargo.lock"));
        assert!(matches_generated("Cargo.lock", "sub/Cargo.lock"));
        assert!(valid_pattern("*.min.js"));
        assert!(!valid_pattern("a*b"));
        assert!(!valid_pattern("-x"));
    }
}
