//! Function-level change history: milestone H1 of
//! `docs/CHANGE_HISTORY_RFC.md`.
//!
//! `hist facts` compiles, for each first-parent commit that changed `.atto`
//! files, both sides of every changed file and compares the functions they
//! declare. The result says which functions a commit changed and in what
//! respect: signature, guard, call edge, value flow, effect, a literal, other
//! body text, or only formatting.
//!
//! A file is compiled next to the other `.atto` files of the same commit, so
//! its imports resolve to the versions it had then. Facts are kept per file
//! content, compiler and content of every file the compiler read, and reused
//! only while all three match.
//!
//! A file the compiler rejects publishes no functions. Its changes are then
//! unknown: the commit is `partial` and the file is listed as a gap, never as
//! "nothing changed". Aspects compare compiler facts (`basis: structural`);
//! that a change *caused* anything is never claimed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::history::{self, HistoryStore};
use crate::update::hex_sha256;
use crate::{err, Result};

pub const DEFAULT_MAX_COMMITS: usize = 200;
pub const DEFAULT_FN_LIMIT: usize = 50;
pub const MAX_FN_LIMIT: usize = 1_000;
const MAX_UPSTREAM_DEPTH: usize = 3;
const MAX_UPSTREAM_FNS: usize = 200;
const SLICE_DEPTH: usize = 6;
const SLICE_LIMIT: usize = 200;
const LIST_LIMIT: usize = 20;
/// Git objects are read in batches below this size.
const BATCH_BYTES: u64 = 32 * 1024 * 1024;

// Placeholder ranking weights, like those in `history.rs`.
const W_SAME_ENTITY: i64 = 40;
const W_UPSTREAM: i64 = 30;

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS fact_units (
  id        INTEGER PRIMARY KEY,
  path      TEXT NOT NULL,
  blob      TEXT NOT NULL,
  compiler  TEXT NOT NULL,
  tree      TEXT,
  outcome   TEXT NOT NULL CHECK (outcome IN ('accepted', 'rejected')),
  reason    TEXT,
  functions TEXT NOT NULL,
  CHECK ((outcome = 'rejected') = (reason IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS fact_units_key ON fact_units(path, blob);
CREATE TABLE IF NOT EXISTS fact_deps (
  unit_id INTEGER NOT NULL REFERENCES fact_units(id),
  path    TEXT NOT NULL,
  blob    TEXT,
  PRIMARY KEY (unit_id, path)
);
CREATE TABLE IF NOT EXISTS fact_commits (
  sha      TEXT PRIMARY KEY REFERENCES commits(sha),
  compiler TEXT NOT NULL,
  state    TEXT NOT NULL CHECK (state IN ('partial', 'complete')),
  retry    INTEGER NOT NULL CHECK (retry IN (0, 1)),
  gaps     TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS fn_changes (
  id        INTEGER PRIMARY KEY,
  sha       TEXT NOT NULL REFERENCES fact_commits(sha),
  fn_key    TEXT NOT NULL,
  old_key   TEXT,
  change    TEXT NOT NULL CHECK (change IN ('added', 'removed', 'modified', 'moved')),
  aspects   TEXT NOT NULL,
  detail    TEXT NOT NULL,
  certainty TEXT NOT NULL CHECK (certainty IN ('EXACT', 'MAY'))
);
CREATE INDEX IF NOT EXISTS fn_changes_key ON fn_changes(fn_key);
CREATE INDEX IF NOT EXISTS fn_changes_sha ON fn_changes(sha);
";

// --------------------------------------------------------- source text ----

/// One lexical token: its text, its 1-based line, and whether it is a literal.
struct Token {
    text: String,
    line: i64,
    literal: bool,
}

/// Split source into tokens without whitespace and comments. This is a
/// scanner, not a parser: it only needs to agree with itself on two versions
/// of one function, and to find matching braces outside strings and comments.
fn tokens(source: &str) -> Vec<Token> {
    let c: Vec<char> = source.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (mut i, mut line) = (0, 1i64);
    let mut out = Vec::new();
    while i < c.len() {
        let (start, at) = (i, line);
        let mut literal = false;
        if c[i].is_whitespace() {
            line += i64::from(c[i] == '\n');
            i += 1;
            continue;
        }
        if c[i] == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c[i] == '/' && c.get(i + 1) == Some(&'*') {
            let mut depth = 0;
            while i < c.len() {
                if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    line += i64::from(c[i] == '\n');
                    i += 1;
                }
            }
            continue;
        }
        if matches!(c[i], '"' | '`' | '\'') {
            // An apostrophe that does not close on its line is punctuation.
            let quote = c[i];
            let mut j = i + 1;
            let mut lines = 0;
            while j < c.len() && c[j] != quote && !(quote == '\'' && c[j] == '\n') {
                lines += i64::from(c[j] == '\n');
                j += if c[j] == '\\' { 2 } else { 1 };
            }
            if c.get(j) == Some(&quote) {
                literal = true;
                i = j;
                line += lines;
            }
            i += 1;
        } else if c[i].is_ascii_digit() {
            literal = true;
            while i < c.len()
                && (word(c[i]) || (c[i] == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())))
            {
                i += 1;
            }
        } else if word(c[i]) {
            while i < c.len() && word(c[i]) {
                i += 1;
            }
        } else {
            i += 1;
        }
        out.push(Token {
            text: c[start..i.min(c.len())].iter().collect(),
            line: at,
            literal,
        });
    }
    out
}

/// Last line of the function declared at `line`: the brace closing its body,
/// or a `;` that ends a bodiless declaration. The compiler's `end_line` is only
/// where the last statement starts.
fn last_line(tokens: &[Token], line: i64, end_line: i64) -> i64 {
    let (mut depth, mut parens) = (0i64, 0i64);
    for t in tokens.iter().filter(|t| t.line >= line && !t.literal) {
        match t.text.as_str() {
            "(" | "[" => parens += 1,
            ")" | "]" => parens -= 1,
            "{" if parens == 0 => depth += 1,
            "}" if parens == 0 => {
                depth -= 1;
                if depth <= 0 {
                    return t.line.max(end_line);
                }
            }
            ";" if parens == 0 && depth == 0 => return t.line.max(end_line),
            _ => {}
        }
    }
    end_line.max(line)
}

// ----------------------------------------------------------- summaries ----

/// What is compared between two versions of a function.
#[derive(Clone, Debug, PartialEq)]
struct FnFacts {
    id: String,
    qname: String,
    line: i64,
    end: i64,
    signature: String,
    full: bool,
    calls: BTreeSet<String>,
    guards: Vec<String>,
    effects: BTreeSet<String>,
    flows: String,
    /// Hash of the tokens, and of the tokens with every literal blanked.
    code: String,
    shape: String,
}

impl FnFacts {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "qname": self.qname, "line": self.line, "end": self.end,
            "signature": self.signature, "full": self.full, "calls": self.calls,
            "guards": self.guards, "effects": self.effects, "flows": self.flows,
            "code": self.code, "shape": self.shape,
        })
    }

    fn from_json(v: &Value) -> Option<FnFacts> {
        let text = |k: &str| v[k].as_str().map(str::to_string);
        let list = |k: &str| -> Option<Vec<String>> {
            v[k].as_array()?
                .iter()
                .map(|x| x.as_str().map(str::to_string))
                .collect()
        };
        Some(FnFacts {
            id: text("id")?,
            qname: text("qname")?,
            line: v["line"].as_i64()?,
            end: v["end"].as_i64()?,
            signature: text("signature")?,
            full: v["full"].as_bool()?,
            calls: list("calls")?.into_iter().collect(),
            guards: list("guards")?,
            effects: list("effects")?.into_iter().collect(),
            flows: text("flows")?,
            code: text("code")?,
            shape: text("shape")?,
        })
    }
}

fn functions_from(text: &str) -> Result<Vec<FnFacts>> {
    let v: Value = serde_json::from_str(text).map_err(err)?;
    v.as_array()
        .and_then(|a| a.iter().map(FnFacts::from_json).collect())
        .ok_or_else(|| "malformed function facts in the history store".into())
}

fn summarize(unit: &crate::facts::Unit, source: &str) -> Vec<FnFacts> {
    let toks = tokens(source);
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
    let mut fns: BTreeMap<String, FnFacts> = BTreeMap::new();
    let mut params: BTreeMap<String, BTreeMap<i64, String>> = BTreeMap::new();
    let mut flows: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in unit.records.iter().filter(|r| r["kind"] == "function") {
        let line = r["line"].as_i64().unwrap_or(0);
        let end = last_line(&toks, line, r["end_line"].as_i64().unwrap_or(line));
        let body = || toks.iter().filter(|t| t.line >= line && t.line <= end);
        let code: Vec<&str> = body().map(|t| t.text.as_str()).collect();
        let shape: Vec<&str> = body()
            .map(|t| if t.literal { "0" } else { t.text.as_str() })
            .collect();
        let mut effects = BTreeSet::new();
        if r["suspends"] == true {
            effects.insert("suspends".to_string());
        }
        let id = text(r, "id");
        let f = FnFacts {
            id: id.clone(),
            qname: text(r, "qname"),
            line,
            end,
            signature: text(r, "ret"),
            full: unit.outcome == "accepted" && r["coverage"] == "full",
            calls: BTreeSet::new(),
            guards: Vec::new(),
            effects,
            flows: String::new(),
            code: hex_sha256(code.join("\u{1f}").as_bytes()),
            shape: hex_sha256(shape.join("\u{1f}").as_bytes()),
        };
        fns.insert(id, f);
    }
    for r in &unit.records {
        let owner = text(r, "fn");
        let Some(f) = fns.get_mut(&owner) else {
            continue;
        };
        match r["kind"].as_str().unwrap_or("") {
            "binding" if r["role"] == "param" => {
                let index = r["param_index"].as_i64().unwrap_or(0);
                params
                    .entry(owner)
                    .or_default()
                    .insert(index, text(r, "type"));
            }
            "call" => {
                let callee = text(r, "callee");
                if callee.starts_with("builtin:") {
                    let e = crate::query::Index::classify_builtin(&callee);
                    if !matches!(e, "pure" | "method" | "builtin") {
                        f.effects.insert(e.to_string());
                    }
                }
                f.calls.insert(callee);
            }
            "guard" => f.guards.push(format!(
                "{}: {}",
                text(r, "form"),
                text(r, "text")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            )),
            "flow" => {
                let edge = format!(
                    "{} <-{}- {}",
                    text(r, "dst"),
                    text(r, "rel"),
                    text(r, "src")
                );
                flows.entry(owner).or_default().insert(edge);
            }
            _ => {}
        }
    }
    for (id, f) in &mut fns {
        let types: Vec<String> = params
            .remove(id)
            .unwrap_or_default()
            .into_values()
            .collect();
        f.signature = format!("({}): {}", types.join(", "), f.signature);
        f.flows = hex_sha256(json!(flows.get(id)).to_string().as_bytes());
    }
    fns.into_values().collect()
}

/// What differs between two versions, most telling first. Empty: nothing.
fn aspects(old: &FnFacts, new: &FnFacts) -> Vec<&'static str> {
    let mut a = Vec::new();
    for (name, differs) in [
        ("signature", old.signature != new.signature),
        ("guard", old.guards != new.guards),
        ("call_edge", old.calls != new.calls),
        ("effect", old.effects != new.effects),
        ("flow", old.flows != new.flows),
    ] {
        if differs {
            a.push(name);
        }
    }
    if a.is_empty() && old.code != new.code {
        a.push(if old.shape == new.shape {
            "literal_only"
        } else {
            "body"
        });
    }
    a
}

fn detail(old: &FnFacts, new: &FnFacts) -> Value {
    let list = |a: &BTreeSet<String>, b: &BTreeSet<String>| -> Vec<String> {
        a.difference(b).take(LIST_LIMIT).cloned().collect()
    };
    let only = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter()
            .filter(|g| !b.contains(g))
            .take(LIST_LIMIT)
            .cloned()
            .collect()
    };
    let mut d = serde_json::Map::new();
    if old.signature != new.signature {
        d.insert(
            "signature".into(),
            json!({"from": old.signature, "to": new.signature}),
        );
    }
    for (name, v) in [
        ("guards_added", only(&new.guards, &old.guards)),
        ("guards_removed", only(&old.guards, &new.guards)),
        ("calls_added", list(&new.calls, &old.calls)),
        ("calls_removed", list(&old.calls, &new.calls)),
        ("effects_added", list(&new.effects, &old.effects)),
        ("effects_removed", list(&old.effects, &new.effects)),
    ] {
        if !v.is_empty() {
            d.insert(name.into(), json!(v));
        }
    }
    // The facts moved although the function's own text did not: an imported
    // file changed in the same commit.
    if old.code == new.code && !aspects(old, new).is_empty() {
        d.insert("own_text_unchanged".into(), json!(true));
    }
    Value::Object(d)
}

#[derive(Debug, PartialEq)]
struct Change {
    key: String,
    old_key: Option<String>,
    change: &'static str,
    aspects: Vec<&'static str>,
    detail: Value,
    certainty: &'static str,
}

/// Compare the functions of one file before and after a commit. `hunks` tell
/// a function whose text was only reformatted from one that was not touched.
fn compare(
    old: Option<(&str, &[FnFacts])>,
    new: Option<(&str, &[FnFacts])>,
    hunks: &[history::Hunk],
) -> Vec<Change> {
    let none: (&str, &[FnFacts]) = ("", &[]);
    let (old_path, before) = old.unwrap_or(none);
    let (new_path, after) = new.unwrap_or(none);
    let moved = old.is_some() && new.is_some() && old_path != new_path;
    let find = |list: &'_ [FnFacts], id: &str| list.iter().position(|f| f.id == id);
    let mut out = Vec::new();
    let mut matched = HashSet::new();
    for f in after {
        let same = find(before, &f.id).or_else(|| {
            // Same name, other arity, and no other candidate on either side.
            let gone: Vec<usize> = (0..before.len())
                .filter(|i| before[*i].qname == f.qname && find(after, &before[*i].id).is_none())
                .collect();
            let fresh = after
                .iter()
                .filter(|n| n.qname == f.qname && find(before, &n.id).is_none())
                .count();
            (gone.len() == 1 && fresh == 1).then(|| gone[0])
        });
        let key = format!("{new_path}::{}", f.id);
        let Some(at) = same else {
            out.push(Change {
                key,
                old_key: None,
                change: "added",
                aspects: Vec::new(),
                detail: json!({"signature": f.signature}),
                certainty: if f.full { "EXACT" } else { "MAY" },
            });
            continue;
        };
        matched.insert(at);
        let o = &before[at];
        let old_key = format!("{old_path}::{}", o.id);
        let mut aspects = aspects(o, f);
        let touched = hunks.iter().any(|h| {
            h.new_len > 0 && h.new_start <= f.end && h.new_start + h.new_len > f.line
                || h.old_len > 0 && h.old_start <= o.end && h.old_start + h.old_len > o.line
        });
        if aspects.is_empty() && touched {
            aspects.push("formatting");
        }
        if aspects.is_empty() && !moved {
            continue;
        }
        out.push(Change {
            change: if aspects.is_empty() {
                "moved"
            } else {
                "modified"
            },
            detail: detail(o, f),
            // Git pairs renamed files by similarity, so that pairing is MAY
            // unless the function is the same on both sides.
            certainty: if o.full && f.full && (!moved || o.code == f.code) {
                "EXACT"
            } else {
                "MAY"
            },
            aspects,
            old_key: (old_key != key).then_some(old_key),
            key,
        });
    }
    for (_, o) in before
        .iter()
        .enumerate()
        .filter(|(i, _)| !matched.contains(i))
    {
        out.push(Change {
            key: format!("{old_path}::{}", o.id),
            old_key: None,
            change: "removed",
            aspects: Vec::new(),
            detail: json!({"signature": o.signature}),
            certainty: if o.full { "EXACT" } else { "MAY" },
        });
    }
    out
}

// --------------------------------------------------------------- trees ----

/// The `.atto` files of one commit: path to (blob, size).
type Tree = BTreeMap<String, (String, u64)>;

/// A path that can be written below the scratch directory and handed to the
/// compiler as an argument.
fn safe_path(path: &str) -> bool {
    path.ends_with(".atto")
        && history::check_path(path).is_ok()
        && !path.chars().any(|c| matches!(c, '\\' | ':'))
}

/// Regular `.atto` files at `commit`. Symlinks, submodules and unusable paths
/// are left out, so a file that imports one is rejected by the compiler.
fn tree_at(repo: &Path, commit: &str) -> Result<Tree> {
    let out = history::git_bytes(repo, &["ls-tree", "-r", "-l", "-z", "--full-tree", commit])?;
    let mut tree = Tree::new();
    for entry in out.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        // Paths that are not UTF-8 cannot be unit paths.
        let Ok(entry) = std::str::from_utf8(entry) else {
            continue;
        };
        let (meta, path) = entry.split_once('\t').ok_or("malformed git tree record")?;
        let f: Vec<&str> = meta.split_whitespace().collect();
        let [mode, "blob", blob, size] = f[..] else {
            continue;
        };
        if matches!(mode, "100644" | "100755") && safe_path(path) {
            if !crate::pr::valid_oid(blob) {
                return Err("malformed git tree record".into());
            }
            let size = size.parse().map_err(|_| "malformed git tree record")?;
            tree.insert(path.to_string(), (blob.to_string(), size));
        }
    }
    Ok(tree)
}

fn tree_id(tree: &Tree) -> String {
    hex_sha256(json!(tree).to_string().as_bytes())
}

/// Read many blobs with one `git cat-file --batch`.
fn read_blobs(repo: &Path, scratch: &Path, blobs: &[&str]) -> Result<Vec<Vec<u8>>> {
    let list = scratch.join("blobs");
    std::fs::write(&list, blobs.join("\n") + "\n").map_err(err)?;
    let stdin = Stdio::from(std::fs::File::open(&list).map_err(err)?);
    let out = history::git_bytes_from(repo, &[], &["cat-file", "--batch"], stdin)?;
    let mut rest = out.as_slice();
    let mut contents = Vec::with_capacity(blobs.len());
    for blob in blobs {
        let bad = || format!("cannot read blob {blob}");
        let eol = rest.iter().position(|b| *b == b'\n').ok_or_else(bad)?;
        let header = std::str::from_utf8(&rest[..eol]).map_err(|_| bad())?;
        let size: usize = header
            .strip_prefix(blob)
            .and_then(|h| h.strip_prefix(" blob "))
            .and_then(|n| n.parse().ok())
            .ok_or_else(bad)?;
        let end = eol + 1 + size;
        if rest.get(end) != Some(&b'\n') {
            return Err(bad());
        }
        contents.push(rest[eol + 1..end].to_vec());
        rest = &rest[end + 1..];
    }
    Ok(contents)
}

struct Compiler {
    path: PathBuf,
    identity: crate::facts::Unit,
    digest: String,
    /// Size and modification time, compared before each commit is stored.
    stamp: (u64, Option<std::time::SystemTime>),
}

fn stamp(path: &Path) -> Result<(u64, Option<std::time::SystemTime>)> {
    let m = std::fs::metadata(path).map_err(err)?;
    Ok((m.len(), m.modified().ok()))
}

/// Why a file has no function facts at a commit.
#[derive(Clone, Debug)]
struct NoFacts {
    reason: String,
    /// The compiler did not get to an answer; asking again may help.
    retry: bool,
}

type Lookup = std::result::Result<Vec<FnFacts>, NoFacts>;

/// A compiled file, ready to store.
struct Compiled {
    functions: Vec<FnFacts>,
    reason: Option<String>,
    deps: Vec<(String, Option<String>)>,
    /// Set when the answer may depend on files the compiler did not list.
    whole_tree: bool,
}

/// Writes commit trees to a scratch directory, one after another, and
/// compiles files there. Nothing in the user's worktree is read or written.
struct Lab<'a> {
    repo: &'a Path,
    compiler: &'a Compiler,
    jobs: usize,
    scratch: crate::update::ScratchDir,
    /// What is in `scratch/tree` now, with the SHA-256 of each content.
    written: BTreeMap<String, (String, String)>,
    compiled: usize,
}

impl<'a> Lab<'a> {
    fn new(repo: &'a Path, compiler: &'a Compiler, jobs: usize) -> Result<Lab<'a>> {
        let scratch = crate::update::ScratchDir::new("atto-index-hist")?;
        std::fs::create_dir(scratch.path().join("tree")).map_err(err)?;
        Ok(Lab {
            repo,
            compiler,
            jobs,
            scratch,
            written: BTreeMap::new(),
            compiled: 0,
        })
    }

    /// Make the scratch tree equal to `tree`, touching only what differs.
    fn checkout(&mut self, tree: &Tree) -> Result<()> {
        let root = self.scratch.path().join("tree");
        let stale: Vec<String> = self
            .written
            .iter()
            .filter(|(p, (blob, _))| tree.get(*p).map(|t| &t.0) != Some(blob))
            .map(|(p, _)| p.clone())
            .collect();
        for path in stale {
            std::fs::remove_file(root.join(&path)).map_err(err)?;
            self.written.remove(&path);
            // A later tree may have a file where this one had a directory.
            let mut dir = Path::new(&path).parent();
            while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
                if std::fs::remove_dir(root.join(d)).is_err() {
                    break;
                }
                dir = d.parent();
            }
        }
        let missing: Vec<(&String, &(String, u64))> = tree
            .iter()
            .filter(|(p, (_, size))| {
                !self.written.contains_key(*p) && *size <= crate::update::SOURCE_LIMIT as u64
            })
            .collect();
        let mut at = 0;
        while at < missing.len() {
            let (mut end, mut bytes) = (at, 0);
            while end < missing.len() && (end == at || bytes + missing[end].1 .1 <= BATCH_BYTES) {
                bytes += missing[end].1 .1;
                end += 1;
            }
            let batch = &missing[at..end];
            let blobs: Vec<&str> = batch.iter().map(|(_, (b, _))| b.as_str()).collect();
            let contents = read_blobs(self.repo, self.scratch.path(), &blobs)?;
            for ((path, (blob, _)), content) in batch.iter().zip(contents) {
                let file = root.join(path);
                std::fs::create_dir_all(file.parent().ok_or("invalid path")?).map_err(err)?;
                // `create_new`: on a case-insensitive disk two paths can be
                // one file; the second must not overwrite the first.
                let created = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&file);
                match created {
                    Ok(mut f) => {
                        use std::io::Write;
                        f.write_all(&content).map_err(err)?;
                        self.written
                            .insert((*path).clone(), (blob.clone(), hex_sha256(&content)));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(err(e)),
                }
            }
            at = end;
        }
        Ok(())
    }

    /// Compile one file of the tree that is checked out.
    fn compile(&self, path: &str, out: &Path) -> std::result::Result<Compiled, NoFacts> {
        let failed = |reason: String| NoFacts {
            reason,
            retry: true,
        };
        let root = self.scratch.path().join("tree");
        let Some((_, sha)) = self.written.get(path) else {
            return Err(NoFacts {
                reason: "file is too large or cannot be written on this system".into(),
                retry: false,
            });
        };
        let source =
            crate::update::read_text_bounded(&root.join(path), crate::update::SOURCE_LIMIT)
                .map_err(|e| NoFacts {
                    reason: e,
                    retry: false,
                })?;
        let mut cmd = Command::new(&self.compiler.path);
        cmd.current_dir(&root)
            .arg("--check")
            .arg(path)
            .arg("--index")
            .arg(out)
            .arg("--index-unit")
            .arg(path);
        let (status, diagnostics) = crate::compiler_watchdog::supervise_declining(
            &mut cmd,
            crate::compiler_watchdog::COMPILER_DEADLINE,
            Some(crate::update::DECLINED),
        )
        .map_err(&failed)?;
        // An import the compiler could not resolve may resolve in another
        // tree, and older compilers do not list what they read.
        let imports = tokens(&source).iter().any(|t| t.text == "import");
        if status.code() == Some(2) {
            return Ok(Compiled {
                functions: Vec::new(),
                reason: Some(first_line(&String::from_utf8_lossy(&diagnostics))),
                deps: Vec::new(),
                whole_tree: true,
            });
        }
        let unit = crate::update::read_facts(out).map_err(&failed)?;
        let id = &self.compiler.identity;
        if unit.path != path
            || unit.sha256 != *sha
            || unit.compiler != id.compiler
            || unit.compiler_version != id.compiler_version
            || unit.compiler_git_sha != id.compiler_git_sha
            || (status.code() == Some(0)) != (unit.outcome == "accepted")
        {
            return Err(failed(
                "compiler facts do not match the source, compiler or exit status".into(),
            ));
        }
        let mut deps = Vec::new();
        for d in &unit.dependencies {
            match (self.written.get(&d.unit), &d.sha256) {
                (Some((blob, sha)), Some(read)) if sha == read => {
                    deps.push((d.unit.clone(), Some(blob.clone())))
                }
                (Some((blob, _)), None) => deps.push((d.unit.clone(), Some(blob.clone()))),
                (None, None) => deps.push((d.unit.clone(), None)),
                _ => {
                    return Err(failed(format!(
                        "compiler read another version of {}",
                        d.unit
                    )))
                }
            }
        }
        let accepted = unit.outcome == "accepted";
        let reason = (!accepted).then(|| {
            let d = unit.diagnostic.as_ref().unwrap_or(&Value::Null);
            first_line(&format!(
                "{}: {}",
                d["code"].as_str().unwrap_or("rejected"),
                d["message"].as_str().unwrap_or("no diagnostic")
            ))
        });
        Ok(Compiled {
            functions: if accepted {
                summarize(&unit, &source)
            } else {
                Vec::new()
            },
            reason,
            whole_tree: !accepted && imports,
            deps,
        })
    }

    /// Facts for `paths` at `tree`, from the store or freshly compiled.
    fn facts(
        &mut self,
        conn: &mut Connection,
        tree: &Tree,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, Lookup>> {
        let digest = self.compiler.digest.clone();
        let mut found = BTreeMap::new();
        let mut todo = Vec::new();
        for path in paths {
            match stored(conn, tree, path, Some(&digest))? {
                Some(l) => {
                    found.insert(path.clone(), l);
                }
                None => todo.push(path.clone()),
            }
        }
        if todo.is_empty() {
            return Ok(found);
        }
        self.checkout(tree)?;
        self.compiled += todo.len();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::Mutex::new(Vec::new());
        let this = &*self;
        std::thread::scope(|s| {
            for _ in 0..this.jobs.min(todo.len()) {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(path) = todo.get(i) else { break };
                    let out = this.scratch.path().join(format!("u{i}.jsonl"));
                    let r = this.compile(path, &out);
                    let _ = std::fs::remove_file(&out);
                    done.lock().unwrap().push((path, r));
                });
            }
        });
        if stamp(&self.compiler.path)? != self.compiler.stamp {
            return Err("compiler changed during hist facts; run it again".into());
        }
        let id = tree_id(tree);
        let tx = conn.transaction().map_err(err)?;
        for (path, r) in done.into_inner().unwrap() {
            let lookup = match r {
                Err(e) => Err(e),
                Ok(c) => {
                    tx.execute(
                        "INSERT INTO fact_units(path, blob, compiler, tree, outcome, reason, functions)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            path,
                            tree.get(path).map(|t| &t.0),
                            digest,
                            c.whole_tree.then_some(&id),
                            if c.reason.is_none() { "accepted" } else { "rejected" },
                            c.reason,
                            Value::from(c.functions.iter().map(FnFacts::to_json).collect::<Vec<_>>()).to_string()
                        ],
                    )
                    .map_err(err)?;
                    let unit = tx.last_insert_rowid();
                    for (dep, blob) in c.deps.iter().filter(|(d, _)| d != path) {
                        tx.execute(
                            "INSERT OR IGNORE INTO fact_deps(unit_id, path, blob) VALUES (?1, ?2, ?3)",
                            params![unit, dep, blob],
                        )
                        .map_err(err)?;
                    }
                    match c.reason {
                        None => Ok(c.functions),
                        Some(reason) => Err(NoFacts {
                            reason,
                            retry: false,
                        }),
                    }
                }
            };
            found.insert(path.clone(), lookup);
        }
        tx.commit().map_err(err)?;
        Ok(found)
    }
}

fn first_line(s: &str) -> String {
    s.trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(300)
        .collect()
}

/// Stored facts for `path` at `tree`: same content, and every file the
/// compiler read has the content it had then. `None` if never compiled so.
/// Without a compiler, the newest matching facts of any compiler.
fn stored(
    conn: &Connection,
    tree: &Tree,
    path: &str,
    compiler: Option<&str>,
) -> Result<Option<Lookup>> {
    let Some((blob, _)) = tree.get(path) else {
        return Ok(Some(Err(NoFacts {
            reason: "not a regular .atto file at this commit".into(),
            retry: false,
        })));
    };
    let mut st = conn
        .prepare_cached(
            "SELECT id, tree, reason, functions FROM fact_units
             WHERE path = ?1 AND blob = ?2 AND (?3 IS NULL OR compiler = ?3) ORDER BY id DESC",
        )
        .map_err(err)?;
    let rows = st
        .query_map(params![path, blob, compiler], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    let mut deps = conn
        .prepare_cached("SELECT path, blob FROM fact_deps WHERE unit_id = ?1")
        .map_err(err)?;
    for (id, whole, reason, functions) in rows {
        if whole.is_some_and(|w| w != tree_id(tree)) {
            continue;
        }
        let same = deps
            .query_map([id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?
            .iter()
            .all(|(p, b)| tree.get(p).map(|t| &t.0) == b.as_ref());
        if same {
            return Ok(Some(match reason {
                Some(reason) => Err(NoFacts {
                    reason,
                    retry: false,
                }),
                None => Ok(functions_from(&functions)?),
            }));
        }
    }
    Ok(None)
}

// ------------------------------------------------------------ backfill ----

pub struct FactsOptions {
    pub repo: PathBuf,
    pub db: PathBuf,
    pub attoc: PathBuf,
    /// Commits to analyze in this run, newest first.
    pub max_commits: usize,
    pub jobs: usize,
}

/// Map commits to the functions they changed. Each commit is stored as it is
/// finished, so an interrupted run loses at most one and the next continues.
pub fn backfill(opts: &FactsOptions) -> Result<Value> {
    if opts.max_commits == 0 || opts.max_commits > history::MAX_COMMITS_LIMIT {
        return Err(format!(
            "max commits must be in 1..={}",
            history::MAX_COMMITS_LIMIT
        ));
    }
    if opts.jobs == 0 || opts.jobs > crate::update::MAX_JOBS {
        return Err(format!("jobs must be in 1..={}", crate::update::MAX_JOBS));
    }
    if !opts.db.is_file() {
        return Err(format!(
            "{}: no history store (run `atto-index hist update` first)",
            opts.db.display()
        ));
    }
    let started = std::time::Instant::now();
    let mut store = HistoryStore::open(&opts.db)?;
    let head = store
        .indexed_head()?
        .ok_or("history store has no indexed HEAD")?;
    let path = crate::update::resolve_attoc(&opts.attoc)?;
    let probe = crate::update::ScratchDir::new("atto-index-probe")?;
    let compiler = Compiler {
        identity: crate::update::attoc_version(&path, probe.path(), None)?,
        digest: crate::update::compiler_digest(&path)?,
        stamp: stamp(&path)?,
        path,
    };
    let shallow =
        history::git_text(&opts.repo, &["rev-parse", "--is-shallow-repository"])?.trim() == "true";
    let (mut commits, _) = history::first_parent_commits(
        &opts.repo,
        &head,
        None,
        history::MAX_COMMITS_LIMIT,
        Some("*.atto"),
    )?;
    commits.reverse();
    // Finished commits stay. One with gaps is worth another look when a
    // different compiler may accept more, or when the last try broke down.
    let mut known: HashMap<String, bool> = HashMap::new();
    {
        let mut st = store
            .conn()
            .prepare(
                "SELECT c.sha, f.sha IS NOT NULL AND (f.state = 'complete' OR (f.compiler = ?1 AND f.retry = 0))
                 FROM commits c LEFT JOIN fact_commits f ON f.sha = c.sha",
            )
            .map_err(err)?;
        let rows = st
            .query_map([&compiler.digest], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?;
        for r in rows {
            let (sha, done) = r.map_err(err)?;
            known.insert(sha, done);
        }
    }
    let relevant = commits
        .iter()
        .filter(|c| known.contains_key(&c.sha))
        .count();
    let todo: Vec<_> = commits
        .iter()
        .filter(|c| known.get(&c.sha) == Some(&false))
        .collect();

    let mut lab = Lab::new(&opts.repo, &compiler, opts.jobs)?;
    // The files at HEAD place a line in its function and give its callees.
    let mut cached = (head.clone(), tree_at(&opts.repo, &head)?);
    let all: BTreeSet<String> = cached.1.keys().cloned().collect();
    let at_head = lab.facts(store.conn_mut(), &cached.1, &all)?;
    let mut rejected: BTreeMap<String, usize> = BTreeMap::new();
    for l in at_head.values() {
        if let Err(n) = l {
            let code = n.reason.split(':').next().unwrap_or("").to_string();
            *rejected.entry(code).or_insert(0) += 1;
        }
    }

    let (mut complete, mut partial, mut changes) = (0usize, 0usize, 0usize);
    for c in todo.iter().take(opts.max_commits) {
        let parent = c.parents.first().map(String::as_str);
        let new_tree = if cached.0 == c.sha {
            std::mem::take(&mut cached.1)
        } else {
            tree_at(&opts.repo, &c.sha)?
        };
        let old_tree = match parent {
            Some(p) => tree_at(&opts.repo, p)?,
            None => Tree::new(),
        };
        let mut gaps: Vec<Value> = Vec::new();
        let mut retry = false;
        let mut found: Vec<Change> = Vec::new();
        if parent.is_none() && shallow {
            gaps.push(json!({"reason": "shallow clone boundary: the parent commit is missing"}));
        } else {
            let atto = |p: &Option<String>| p.as_deref().is_some_and(|p| p.ends_with(".atto"));
            let patches: Vec<_> = history::diff(&opts.repo, parent, &c.sha, false)?
                .into_iter()
                .filter(|p| atto(&p.old_path) || atto(&p.new_path))
                .collect();
            let side = |new: bool| -> BTreeSet<String> {
                patches
                    .iter()
                    .filter(|p| !p.unsupported)
                    .filter_map(|p| if new { &p.new_path } else { &p.old_path }.clone())
                    .filter(|p| p.ends_with(".atto"))
                    .collect()
            };
            let (old_paths, new_paths) = (side(false), side(true));
            let new_facts = lab.facts(store.conn_mut(), &new_tree, &new_paths)?;
            let old_facts = lab.facts(store.conn_mut(), &old_tree, &old_paths)?;
            for p in &patches {
                if p.unsupported {
                    gaps.push(json!({
                        "path": p.new_path.as_ref().or(p.old_path.as_ref()),
                        "reason": "not a regular text file on both sides",
                    }));
                    continue;
                }
                let mut blocked = false;
                let mut pick =
                    |path: &Option<String>, facts: &BTreeMap<String, Lookup>, side: &str| {
                        let path = path.as_ref().filter(|p| p.ends_with(".atto"))?;
                        match facts.get(path) {
                            Some(Ok(f)) => return Some((path.clone(), f.clone())),
                            Some(Err(n)) => {
                                retry |= n.retry;
                                gaps.push(json!({"path": path, "side": side, "reason": n.reason}));
                            }
                            None => {
                                gaps.push(json!({"path": path, "side": side, "reason": "no facts"}))
                            }
                        }
                        blocked = true;
                        None
                    };
                let old = pick(&p.old_path, &old_facts, "before");
                let new = pick(&p.new_path, &new_facts, "after");
                if !blocked {
                    fn view(s: &Option<(String, Vec<FnFacts>)>) -> Option<(&str, &[FnFacts])> {
                        s.as_ref().map(|(p, f)| (p.as_str(), f.as_slice()))
                    }
                    found.extend(compare(view(&old), view(&new), &p.hunks));
                }
            }
        }
        let tx = store.conn_mut().transaction().map_err(err)?;
        tx.execute("DELETE FROM fn_changes WHERE sha = ?1", [&c.sha])
            .map_err(err)?;
        tx.execute(
            "INSERT INTO fact_commits(sha, compiler, state, retry, gaps) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(sha) DO UPDATE SET compiler = excluded.compiler, state = excluded.state,
               retry = excluded.retry, gaps = excluded.gaps",
            params![
                c.sha,
                compiler.digest,
                if gaps.is_empty() { "complete" } else { "partial" },
                i64::from(retry),
                json!(gaps).to_string()
            ],
        )
        .map_err(err)?;
        for f in &found {
            tx.execute(
                "INSERT INTO fn_changes(sha, fn_key, old_key, change, aspects, detail, certainty)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    c.sha,
                    f.key,
                    f.old_key,
                    f.change,
                    json!(f.aspects).to_string(),
                    f.detail.to_string(),
                    f.certainty
                ],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        changes += found.len();
        if gaps.is_empty() {
            complete += 1;
        } else {
            partial += 1;
        }
        // The next older commit's tree is usually this one's parent tree.
        cached = (parent.unwrap_or("").to_string(), old_tree);
    }
    let analyzed = complete + partial;
    Ok(json!({
        "query": "hist facts",
        "head": head,
        "compiler": {
            "name": compiler.identity.compiler,
            "version": compiler.identity.compiler_version,
            "digest": compiler.digest,
        },
        "commits_changing_atto": relevant,
        "analyzed": analyzed,
        "complete": complete,
        "partial": partial,
        "remaining": todo.len() - analyzed,
        "function_changes": changes,
        "files_compiled": lab.compiled,
        "files_at_head": {
            "accepted": at_head.values().filter(|l| l.is_ok()).count(),
            "without_facts": rejected.values().sum::<usize>(),
            "reasons": rejected,
        },
        "elapsed_ms": started.elapsed().as_millis() as u64,
    }))
}

// ------------------------------------------------------------- queries ----

/// One recorded change, as both queries report it.
struct Row {
    sha: String,
    old_key: Option<String>,
    change: String,
    aspects: Vec<String>,
    committed_at: i64,
    is_merge: bool,
    json: Value,
}

/// Position of each commit on the indexed first-parent line, newest first.
/// Commits that history rewriting left behind are not in it.
fn line_of(repo: &Path, head: &str) -> Result<HashMap<String, usize>> {
    let out = history::git_text(repo, &["rev-list", "--first-parent", head])?;
    Ok(out
        .lines()
        .enumerate()
        .map(|(i, s)| (s.to_string(), i))
        .collect())
}

fn changes_of(conn: &Connection, key: &str, order: &HashMap<String, usize>) -> Result<Vec<Row>> {
    let mut st = conn
        .prepare_cached(
            "SELECT f.sha, f.old_key, f.change, f.aspects, f.detail, f.certainty, c.committed_at, c.is_merge
             FROM fn_changes f JOIN commits c ON c.sha = f.sha WHERE f.fn_key = ?1",
        )
        .map_err(err)?;
    let rows = st
        .query_map([key], |r| {
            let sha: String = r.get(0)?;
            let old_key: Option<String> = r.get(1)?;
            let change: String = r.get(2)?;
            let aspects: Vec<String> =
                serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default();
            let detail: Value = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
            let json = json!({
                "fn_key": key, "old_key": old_key, "change": change, "aspects": aspects,
                "detail": detail, "basis": "structural", "certainty": r.get::<_, String>(5)?,
            });
            Ok(Row {
                sha,
                old_key,
                change,
                aspects,
                committed_at: r.get(6)?,
                is_merge: r.get::<_, i64>(7)? == 1,
                json,
            })
        })
        .map_err(err)?;
    let mut rows = rows
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    rows.retain(|r| order.contains_key(&r.sha));
    rows.sort_by_key(|r| order[&r.sha]);
    Ok(rows)
}

/// Every recorded change of a function, newest first, continuing under the
/// name it had before a file rename or arity change. Also returns every file
/// it has lived in.
fn lineage(
    conn: &Connection,
    key: &str,
    order: &HashMap<String, usize>,
) -> Result<(Vec<Row>, BTreeSet<String>)> {
    let mut out = Vec::new();
    let mut files = BTreeSet::new();
    let mut key = key.to_string();
    let mut from = 0;
    loop {
        files.insert(unit_of(&key).to_string());
        let mut next = None;
        for r in changes_of(conn, &key, order)? {
            let at = order[&r.sha];
            if at < from {
                continue;
            }
            let renamed = r.old_key.clone();
            out.push(r);
            if let Some(old) = renamed {
                next = Some((old, at + 1));
                break;
            }
        }
        match next {
            // `from` only grows, so a rename back and forth still ends.
            Some((old, at)) => (key, from) = (old, at),
            None => return Ok((out, files)),
        }
    }
}

fn unit_of(key: &str) -> &str {
    key.split_once("::").map_or(key, |(u, _)| u)
}

/// What the store does not know about changes to these files.
fn file_gaps(
    conn: &Connection,
    files: &BTreeSet<String>,
    order: &HashMap<String, usize>,
) -> Result<Vec<Value>> {
    let mut st = conn
        .prepare(
            "SELECT DISTINCT h.sha, f.gaps FROM hunks h LEFT JOIN fact_commits f ON f.sha = h.sha
             WHERE h.old_path = ?1 OR h.new_path = ?1",
        )
        .map_err(err)?;
    let (mut unanalyzed, mut unknown) = (BTreeSet::new(), BTreeMap::new());
    for file in files {
        let rows = st
            .query_map([file], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(err)?;
        for r in rows {
            let (sha, gaps) = r.map_err(err)?;
            let Some(at) = order.get(&sha).copied() else {
                continue;
            };
            let Some(gaps) = gaps else {
                unanalyzed.insert(sha);
                continue;
            };
            let gaps: Vec<Value> = serde_json::from_str(&gaps).unwrap_or_default();
            for g in gaps {
                if g["path"].is_null() || g["path"] == file.as_str() {
                    unknown.insert((at, sha.clone()), g);
                }
            }
        }
    }
    let mut out = Vec::new();
    if !unanalyzed.is_empty() {
        out.push(json!(format!(
            "{} commit(s) that touched this function's file are not analyzed yet; run `atto-index hist facts`",
            unanalyzed.len()
        )));
    }
    let total = unknown.len();
    for ((_, sha), mut g) in unknown.into_iter().take(LIST_LIMIT) {
        g["sha"] = json!(sha);
        g["effect"] = json!("this commit may have changed the function; no facts to tell");
        out.push(g);
    }
    if total > LIST_LIMIT {
        out.push(json!(format!(
            "{} more commits without facts",
            total - LIST_LIMIT
        )));
    }
    Ok(out)
}

fn enclosing(functions: &[FnFacts], line: i64) -> Option<&FnFacts> {
    functions
        .iter()
        .filter(|f| f.line <= line && line <= f.end)
        .min_by_key(|f| f.end - f.line)
}

/// Resolve a full key, a `name/arity` or `name` that only one file declares,
/// or `PATH:LINE` at the indexed HEAD.
fn resolve_key(conn: &Connection, tree: &Tree, spec: &str) -> Result<String> {
    if spec.is_empty() || spec.len() > 8192 || spec.chars().any(char::is_control) {
        return Err("invalid function key".into());
    }
    if !spec.contains("::") {
        if let Ok((path, line)) = history::parse_loc(spec) {
            return match stored(conn, tree, &path, None)? {
                Some(Ok(f)) => enclosing(&f, line)
                    .map(|f| format!("{path}::{}", f.id))
                    .ok_or_else(|| format!("no function encloses {spec} at the indexed HEAD")),
                Some(Err(n)) => Err(format!(
                    "no facts for {path} at the indexed HEAD: {}",
                    n.reason
                )),
                None => Err(format!("no facts for {path}; run `atto-index hist facts`")),
            };
        }
    }
    // Functions at HEAD first: an old name or arity must not make the current
    // one ambiguous.
    let mut current = BTreeSet::new();
    for path in tree.keys() {
        if let Some(Ok(f)) = stored(conn, tree, path, None)? {
            current.extend(f.iter().map(|f| format!("{path}::{}", f.id)));
        }
    }
    let mut past: BTreeSet<String> = BTreeSet::new();
    let mut st = conn
        .prepare("SELECT fn_key FROM fn_changes UNION SELECT old_key FROM fn_changes WHERE old_key IS NOT NULL")
        .map_err(err)?;
    for k in st.query_map([], |r| r.get(0)).map_err(err)? {
        past.insert(k.map_err(err)?);
    }
    if current.contains(spec) || past.contains(spec) {
        return Ok(spec.to_string());
    }
    for keys in [&current, &past] {
        let matches: Vec<&String> = keys
            .iter()
            .filter(|k| {
                let id = k.split_once("::").map_or("", |(_, id)| id);
                id == spec || id.rsplit_once('/').is_some_and(|(name, _)| name == spec)
            })
            .collect();
        match matches[..] {
            [] => continue,
            [one] => return Ok(one.clone()),
            _ => {
                return Err(format!(
                    "{spec:?} names {} functions; use a full key such as: {}",
                    matches.len(),
                    matches
                        .iter()
                        .take(8)
                        .map(|m| m.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
        }
    }
    Err(format!("no function {spec:?} in the recorded history"))
}

/// Every commit that changed a function, newest first.
pub fn fn_in_repo(repo: &Path, db: &Path, spec: &str, limit: usize) -> Result<Value> {
    if limit == 0 || limit > MAX_FN_LIMIT {
        return Err(format!("limit must be in 1..={MAX_FN_LIMIT}"));
    }
    let store = HistoryStore::open_readonly(db)?;
    let conn = store.conn();
    if !has_facts(conn)? {
        return Err("no function facts in the history store; run `atto-index hist facts`".into());
    }
    let head = store
        .indexed_head()?
        .ok_or("history store has no indexed HEAD")?;
    let tree = tree_at(repo, &head)?;
    let key = resolve_key(conn, &tree, spec)?;
    let order = line_of(repo, &head)?;
    let (rows, files) = lineage(conn, &key, &order)?;
    let total = rows.len();
    let changes: Vec<Value> = rows
        .into_iter()
        .take(limit)
        .map(|r| {
            let mut v = r.json;
            v["sha"] = json!(r.sha);
            v["committed_at"] = json!(r.committed_at);
            v["is_merge"] = json!(r.is_merge);
            v
        })
        .collect();
    let mut v = json!({
        "query": "hist fn",
        "fn_key": key,
        "indexed_head": head,
        "changes": changes,
        "total": total,
        "truncated": total > limit,
        "gaps": file_gaps(conn, &files, &order)?,
    });
    history::annotate_staleness(repo, &mut v);
    Ok(v)
}

/// Whether `hist facts` has run. A store written before H1 has no such table
/// until the next update.
fn has_facts(conn: &Connection) -> Result<bool> {
    let table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'fact_units'",
            [],
            |_| Ok(()),
        )
        .optional()
        .map_err(err)?;
    if table.is_none() {
        return Ok(false);
    }
    conn.query_row("SELECT EXISTS (SELECT 1 FROM fact_units)", [], |r| r.get(0))
        .map_err(err)
}

/// A reason from the function-level channels of `hist suspects`.
pub(crate) struct Found {
    pub(crate) sha: String,
    pub(crate) committed_at: i64,
    pub(crate) is_merge: bool,
    pub(crate) base: i64,
    pub(crate) terms: Value,
    pub(crate) json: Value,
}

pub(crate) struct Channels {
    pub(crate) found: Vec<Found>,
    pub(crate) same_entity: String,
    pub(crate) upstream: String,
    pub(crate) function: Value,
    pub(crate) gaps: Vec<Value>,
}

fn aspect_weight(aspects: &[String]) -> i64 {
    aspects
        .iter()
        .map(|a| match a.as_str() {
            "signature" | "guard" => 8,
            "call_edge" => 6,
            "flow" | "effect" => 5,
            "body" | "literal_only" => 4,
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

/// Formatting and plain moves cannot have introduced a defect; they are shown
/// with no weight of their own.
fn inert(r: &Row) -> bool {
    r.change == "moved" || r.aspects.iter().any(|a| a == "formatting")
}

/// Commits that changed the function around `path:line`, or something it
/// depends on, both at the indexed HEAD.
pub(crate) fn channels(
    store: &HistoryStore,
    repo: &Path,
    head: &str,
    path: &str,
    line: i64,
) -> Result<Channels> {
    let conn = store.conn();
    let none = |why: &str| {
        Ok(Channels {
            found: Vec::new(),
            same_entity: format!("unavailable: {why}"),
            upstream: format!("unavailable: {why}"),
            function: Value::Null,
            gaps: Vec::new(),
        })
    };
    if !path.ends_with(".atto") {
        return none("not an .atto file");
    }
    if !has_facts(conn)? {
        return none("no function facts; run `atto-index hist facts`");
    }
    let tree = tree_at(repo, head)?;
    let functions = match stored(conn, &tree, path, None)? {
        Some(Ok(f)) => f,
        Some(Err(n)) => return none(&format!("no facts for this file: {}", n.reason)),
        None => {
            return none("this file has no facts at the indexed HEAD; run `atto-index hist facts`")
        }
    };
    let Some(f) = enclosing(&functions, line) else {
        return none("no function encloses this line");
    };
    let key = format!("{path}::{}", f.id);
    let order = line_of(repo, head)?;
    let mut found = Vec::new();
    let mut push = |r: Row, channel: &str, weight: i64, via: Value| {
        let inert = inert(&r);
        let aspect = if inert { 0 } else { aspect_weight(&r.aspects) };
        let weight = if inert { 0 } else { weight };
        let mut json = r.json;
        json["channel"] = json!(channel);
        if let Some(m) = via.as_object() {
            for (k, v) in m {
                json[k] = v.clone();
            }
        }
        let mut terms = json!({"aspect": aspect});
        terms[channel] = json!(weight);
        found.push(Found {
            sha: r.sha,
            committed_at: r.committed_at,
            is_merge: r.is_merge,
            base: weight + aspect,
            terms,
            json,
        });
    };
    let (rows, files) = lineage(conn, &key, &order)?;
    for r in rows {
        push(r, "same_entity", W_SAME_ENTITY, Value::Null);
    }
    let mut gaps = file_gaps(conn, &files, &order)?;
    let same_entity = if gaps.is_empty() {
        "used".to_string()
    } else {
        "partial: see gaps".to_string()
    };

    // Callees, nearest first, then whatever else the line's value came from.
    let mut upstream: BTreeMap<String, (usize, Value)> = BTreeMap::new();
    let mut missing: BTreeMap<String, String> = BTreeMap::new();
    let mut truncated = false;
    let mut queue = VecDeque::from([(key.clone(), f.calls.clone(), 0usize, vec![key.clone()])]);
    while let Some((caller, calls, depth, trail)) = queue.pop_front() {
        for callee in calls {
            if callee.starts_with("builtin:") {
                continue;
            }
            let callee = if callee.contains("::") {
                callee
            } else {
                format!("{}::{callee}", unit_of(&caller))
            };
            if callee == key || upstream.contains_key(&callee) {
                continue;
            }
            let unit = unit_of(&callee).to_string();
            let target = match stored(conn, &tree, &unit, None)? {
                Some(Ok(fns)) => fns
                    .into_iter()
                    .find(|f| callee == format!("{unit}::{}", f.id)),
                Some(Err(n)) => {
                    missing.insert(callee, n.reason);
                    continue;
                }
                None => None,
            };
            let Some(target) = target else {
                missing.insert(callee, "no such function in the recorded facts".into());
                continue;
            };
            if upstream.len() >= MAX_UPSTREAM_FNS {
                truncated = true;
                break;
            }
            let mut trail = trail.clone();
            trail.push(callee.clone());
            upstream.insert(
                callee.clone(),
                (
                    depth + 1,
                    json!({"via": "callee", "depth": depth + 1, "path": trail}),
                ),
            );
            if depth + 1 < MAX_UPSTREAM_DEPTH {
                queue.push_back((callee, target.calls, depth + 1, trail));
            }
        }
    }
    let slice = match sliced(conn, repo, &tree, path, line)? {
        Ok(keys) => {
            for (k, at) in keys.into_iter().filter(|(k, _)| *k != key) {
                let via = json!({"via": "slice", "depth": 1, "at": at});
                upstream.insert(k, (1, via));
            }
            "used"
        }
        Err(why) => {
            gaps.push(json!(format!("backward slice not used: {why}")));
            "callees only"
        }
    };
    for (k, (depth, via)) in &upstream {
        for mut r in lineage(conn, k, &order)?.0 {
            // True of the function at HEAD, not checked at that commit.
            r.json["certainty"] = json!("MAY");
            push(r, "upstream", W_UPSTREAM / *depth as i64, via.clone());
        }
    }
    for (callee, reason) in missing.iter().take(LIST_LIMIT) {
        gaps.push(json!({"callee": callee, "reason": reason}));
    }
    if missing.len() > LIST_LIMIT || truncated {
        gaps.push(json!(
            "upstream functions are incomplete: too many to follow"
        ));
    }
    Ok(Channels {
        found,
        same_entity,
        upstream: match (slice, missing.is_empty() && !truncated) {
            ("used", true) => "used".into(),
            (s, true) => format!("partial: {s}"),
            _ => "partial: see gaps".into(),
        },
        function: json!({
            "fn_key": key, "lines": [f.line, f.end], "upstream_functions": upstream.len(),
        }),
        gaps,
    })
}

type Sliced = std::result::Result<BTreeMap<String, Vec<String>>, String>;

/// Functions holding statements in the backward slice of `path:line`, from
/// the static index. It describes the worktree, so each file counts only when
/// its indexed content is the content at the indexed HEAD.
fn sliced(conn: &Connection, repo: &Path, tree: &Tree, path: &str, line: i64) -> Result<Sliced> {
    let db = crate::update::default_db(repo);
    if !db.is_file() {
        return Ok(Err("no static index; run `atto-index update`".into()));
    }
    let store = match crate::store::Store::open_readonly(&db) {
        Ok(s) => s,
        Err(e) => return Ok(Err(format!("static index: {e}"))),
    };
    let mut fresh: HashMap<String, bool> = HashMap::new();
    let mut is_fresh = |unit: &str| -> Result<bool> {
        if let Some(f) = fresh.get(unit) {
            return Ok(*f);
        }
        let indexed: Option<String> = store
            .conn
            .query_row("SELECT sha256 FROM units WHERE path = ?1", [unit], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)?;
        let f = match (indexed, tree.get(unit)) {
            (Some(sha), Some((blob, _))) => {
                sha == hex_sha256(&history::git_bytes(repo, &["cat-file", "blob", blob])?)
            }
            _ => false,
        };
        fresh.insert(unit.to_string(), f);
        Ok(f)
    };
    if !is_fresh(path)? {
        return Ok(Err(
            "the static index has another version of this file; run `atto-index update`".into(),
        ));
    }
    let v = match crate::query::Index::new(&store.conn).slice(
        &format!("{path}:{line}"),
        true,
        SLICE_DEPTH,
        SLICE_LIMIT,
    ) {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let mut keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in v["statements"].as_array().into_iter().flatten() {
        let Some((unit, l)) = s["at"].as_str().and_then(|a| a.rsplit_once(':')) else {
            continue;
        };
        let Ok(l) = l.parse::<i64>() else { continue };
        if !is_fresh(unit)? {
            continue;
        }
        if let Some(Ok(fns)) = stored(conn, tree, unit, None)? {
            if let Some(f) = enclosing(&fns, l) {
                let at = keys.entry(format!("{unit}::{}", f.id)).or_default();
                if at.len() < LIST_LIMIT {
                    at.push(format!("{unit}:{l}"));
                }
            }
        }
    }
    Ok(Ok(keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(s: &str) -> Vec<String> {
        tokens(s).into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn tokens_ignore_layout_and_comments_but_not_strings() {
        assert_eq!(
            texts("a  =\n b+1.5; // x\n/* y /* z */ } */c"),
            ["a", "=", "b", "+", "1.5", ";", "c"]
        );
        assert_eq!(
            texts(r#"f("// { \" }", 'x')"#),
            ["f", "(", r#""// { \" }""#, ",", "'x'", ")"]
        );
        // Joining words is a change; an unclosed quote is punctuation.
        assert_ne!(texts("return x"), texts("returnx"));
        assert_eq!(texts("a' b\n'"), ["a", "'", "b", "'"]);
        // Anything ends, including unterminated strings and comments.
        for s in ["\"abc", "/* a /* b */", "`x\\", "\"\\"] {
            texts(s);
        }
        let lines: Vec<i64> = tokens("a\n\"x\ny\" b\n/*\n*/ c")
            .iter()
            .map(|t| t.line)
            .collect();
        assert_eq!(lines, [1, 2, 3, 5]);
    }

    #[test]
    fn a_function_ends_at_its_closing_brace() {
        let end = |s: &str, line, end| last_line(&tokens(s), line, end);
        let two =
            "fnc a(): int {\n  if x {\n    return \"}\";\n  }\n}\nfnc b(): int { return 1; }\n";
        assert_eq!(end(two, 1, 3), 5);
        assert_eq!(end(two, 6, 6), 6);
        assert_eq!(end("fnc a(): int;\nfnc b() {\n}\n", 1, 1), 1);
        assert_eq!(end("fnc a({int x} o): int {\n  f({\n  });\n}\n", 1, 2), 4);
        assert_eq!(end("fnc a(): int {\n  return 1;\n", 1, 2), 2);
    }

    #[test]
    fn facts_survive_storage_and_bad_rows_are_refused() {
        let f = FnFacts {
            id: "m.f/1".into(),
            qname: "m.f".into(),
            line: 3,
            end: 9,
            signature: "(int): int".into(),
            full: true,
            calls: ["a/0".to_string()].into(),
            guards: vec!["if: x".into()],
            effects: BTreeSet::new(),
            flows: "h".into(),
            code: "c".into(),
            shape: "s".into(),
        };
        let text = json!([f.to_json()]).to_string();
        assert_eq!(functions_from(&text).unwrap(), vec![f]);
        for bad in ["{}", "[{}]", "nope"] {
            assert!(functions_from(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn paths_that_could_leave_the_scratch_tree_are_refused() {
        for ok in ["a.atto", "src/b c.atto"] {
            assert!(safe_path(ok), "{ok}");
        }
        for bad in [
            "../a.atto",
            "/a.atto",
            "a/../b.atto",
            "-a.atto",
            "c:a.atto",
            "a\\b.atto",
            "a.rs",
            ".//a.atto",
        ] {
            assert!(!safe_path(bad), "{bad}");
        }
    }
}
