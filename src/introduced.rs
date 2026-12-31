//! When a declaration first reached the main branch, and what last changed it.
//!
//! Read from Git on demand; nothing is stored. "First on main" is the oldest
//! first-parent commit of the main branch whose diff touches the declaration's
//! header, so work done on a branch counts from the day it was merged. File
//! renames are followed; a declaration moved between files counts from the move.

use std::path::Path;

use serde_json::{json, Value};

use crate::history::git_text;
use crate::Result;

const FORMAT: &str = "--format=%H%x1f%cI%x1f%P%x1f%s";

struct Commit {
    sha: String,
    date: String,
    parents: usize,
    subject: String,
}

impl Commit {
    fn parse(line: &str) -> Option<Commit> {
        let mut f = line.splitn(4, '\u{1f}');
        Some(Commit {
            sha: f.next()?.to_string(),
            date: f.next()?.to_string(),
            parents: f.next()?.split_whitespace().count(),
            subject: f.next()?.to_string(),
        })
    }
    fn json(&self) -> Value {
        json!({"commit": self.sha, "date": self.date, "subject": crate::code_scan::clip(&self.subject, 200),
            "pull_request": pull_request(&self.subject)})
    }
}

/// `Merge pull request #12 from …` and `Title (#12)`.
fn pull_request(subject: &str) -> Option<u64> {
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok();
    match subject.strip_prefix("Merge pull request #") {
        Some(rest) => digits(rest),
        None => digits(subject.strip_suffix(')')?.rsplit_once("(#")?.1),
    }
}

/// Matches a line that declares `name`, not one that uses it.
fn header(kind: &str, name: &str) -> Option<String> {
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let (start, end) = ("(^|[^[:alnum:]_])", "([^[:alnum:]_]|$)");
    let words = match kind {
        "function" | "method" if name == "constructor" => return Some(format!("{start}constructor[[:space:]]*\\(")),
        "function" | "method" => "(fnc|fn|routine|mtd)",
        "class" | "struct" | "trait" | "supervisor" | "container" | "module" | "dimension" | "unit" => kind,
        "enum" => "(enum|union)",
        "interface" => "(interface|protocol|contract)",
        "actor" => "(actor|isoactor)",
        "type" => "(type|newtype)",
        "constant" => "(const|val|let)",
        _ => return None,
    };
    // `fnc name(`, `mtd (self: T) name(`, `fnc int <- name(`.
    let between = if words.starts_with("(fnc") { "([^;{}=]*[^[:alnum:]_;{}=])?" } else { "[^;{}=(]*" };
    Some(format!("{start}{words}[[:space:]]+{between}{name}{end}"))
}

/// The branch to answer for: the remote's default, else a local `main`.
fn main_branch(repo: &Path) -> Result<String> {
    ["origin/HEAD", "origin/main", "origin/master", "main", "master"]
        .into_iter()
        .find(|b| crate::history::resolve_commit(repo, b).is_ok())
        .map(str::to_string)
        .ok_or_else(|| "no main branch found (looked for origin/HEAD, origin/main, origin/master, main, master)".into())
}

/// The oldest commit in `walk` that adds or removes the declaration in the file
/// now at `pathspec`, followed through renames, and the file's name back then.
fn oldest(repo: &Path, walk: &[&str], pattern: &str, pathspec: &str) -> Result<Option<(Commit, String)>> {
    let grep = format!("-G{pattern}");
    let mut args = vec!["log", "--follow", "--name-only", FORMAT, &grep];
    args.extend(walk);
    args.extend(["--", pathspec]);
    let log = git_text(repo, &args)?;
    let mut last = None;
    for line in log.lines().filter(|l| !l.is_empty()) {
        match Commit::parse(line) {
            Some(c) => last = Some((c, String::new())),
            None => {
                if let Some((_, path)) = &mut last {
                    *path = line.to_string();
                }
            }
        }
    }
    Ok(last)
}

/// `path` is relative to `repo`, which may be a directory inside a checkout.
pub fn introduced(repo: &Path, path: &str, qname: &str, kind: &str) -> Result<Value> {
    let branch = main_branch(repo)?;
    let tip = crate::history::resolve_commit(repo, &branch)?;
    let name = qname.rsplit('.').next().unwrap_or(qname);
    let mut out = json!({"known": true, "branch": branch, "tip": tip, "basis": "git"});
    let Some(pattern) = header(kind, name) else {
        return Ok(json!({"known": false, "branch": branch, "why": format!("history is not tracked for a {kind}")}));
    };
    // The declaration as main has it, found by the same scanner.
    let source = git_text(repo, &["show", &format!("{tip}:./{path}")]).ok();
    let lines = source.as_deref().and_then(|s| {
        let scan = crate::code_scan::scan(s);
        scan.symbols.iter().find(|x| x.qname == qname).map(|x| (x.line, x.end_line))
    });
    out["on_main"] = json!(lines.is_some());
    let main = ["--first-parent", "-m", tip.as_str()];
    let first = oldest(repo, &main, &pattern, &format!(":(literal){path}"))?;
    if let Some((c, file)) = &first {
        out["first_on_main"] = c.json();
        out["first_on_main"]["file"] = json!(file);
        if c.parents > 1 {
            // The commit on the merged branch that wrote it.
            let range = format!("{}^1..{}", c.sha, c.sha);
            if let Some((w, _)) = oldest(repo, &["--no-merges", &range], &pattern, &format!(":(top,literal){file}"))? {
                out["written_in"] = w.json();
            }
        }
    }
    if let Some((from, to)) = lines {
        let blame = git_text(repo, &["blame", "--first-parent", "--porcelain", "-L", &format!("{from},{to}"), &tip, "--", path])?;
        // Porcelain repeats `committer-time` once per commit, after its header line.
        let (mut sha, mut best): (&str, Option<(i64, &str)>) = ("", None);
        for l in blame.lines() {
            let word = l.split(' ').next().unwrap_or("");
            if word.len() >= 40 && word.bytes().all(|b| b.is_ascii_hexdigit()) {
                sha = word;
            } else if let Some(t) = l.strip_prefix("committer-time ").and_then(|t| t.parse().ok()) {
                if best.is_none_or(|b| b.0 < t) {
                    best = Some((t, sha));
                }
            }
        }
        if let Some((_, sha)) = best {
            out["last_changed"] = git_text(repo, &["log", "-1", FORMAT, sha])?
                .lines()
                .find_map(Commit::parse)
                .map_or(Value::Null, |c| c.json());
        }
    }
    if first.is_none() && lines.is_none() {
        out["note"] = json!("not on the main branch: it exists only in this working tree or another branch");
    }
    Ok(out)
}

/// As `introduced`, with a failure reported in place instead of losing the rest.
pub fn attach(repo: &Path, reply: &mut Value, id: &(String, String, String)) {
    reply["history"] = introduced(repo, &id.0, &id.1, &id.2)
        .unwrap_or_else(|e| json!({"known": false, "why": e}));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_requests_come_from_merge_and_squash_subjects() {
        assert_eq!(pull_request("Merge pull request #209 from atto-lang/x"), Some(209));
        assert_eq!(pull_request("Add a thing (#41)"), Some(41));
        assert_eq!(pull_request("Fix issue #41"), None);
    }

    #[test]
    fn only_plain_names_reach_the_pattern() {
        assert!(header("function", "a.*").is_none());
        assert!(header("field", "a").is_none());
        assert!(header("function", "take").is_some());
    }
}
