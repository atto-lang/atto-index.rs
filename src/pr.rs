//! PR-scoped semantic analysis: `atto index pr --base REF --head REF`.
//!
//! For one pull request (or any two commits), fresh compiler facts are
//! produced for three trees read straight from git objects, so the worktree
//! is never touched: the merge base, the base tip and the head tip. Facts
//! are cached by (blob sha, unit path, compiler version), so a re-run only
//! compiles blobs it has not seen. The report is meant for an LLM (or human)
//! reviewing or merging the PR:
//!
//! * `head_changes` / `base_changes`: functions added, removed or modified
//!   since the merge base. A position-free fingerprint per function lists
//!   what changed: signature, return type, calls added/removed, guards,
//!   lineage.
//! * `impact`: transitive callers, in the head tree, of every function the
//!   PR modified, with call-site conditions.
//! * `textual_conflicts`: `git merge-tree --write-tree` conflicts, with the
//!   functions each side changed in those files.
//! * `semantic_conflicts`: what git cannot see. The same function changed on
//!   both sides; one side changes a signature or removes a function the other
//!   side newly calls; one side changes a function's behavior while the other
//!   adds callers that may rely on the old behavior.
//! * `coverage` (with `--runtime runtime.sqlite`): for changed head
//!   functions, the uncovered sites from an atto-coverage map whose
//!   `static_manifest_sha256` equals the head unit's facts digest. Evidence
//!   from another build is reported as stale and never counted.
//!
//! Every function key is `unit::qname/arity`. Units the compiler rejected
//! are listed; their functions are `partial`, never silently skipped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::facts::Unit;
use crate::{err, Result};

pub struct PrOptions {
    pub repo: PathBuf,
    pub base: String,
    pub head: String,
    pub attoc: PathBuf,
    pub cache: PathBuf,
    pub runtime: Option<PathBuf>,
    pub impact_depth: usize,
}

/// Refs we pass to git must not be options or contain shell/meta syntax.
pub fn valid_ref(r: &str) -> bool {
    !r.is_empty()
        && r.len() <= 200
        && !r.starts_with('-')
        && !r.contains("..")
        && r.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/~^-@".contains(c))
}

fn git(repo: &Path, args: &[&str]) -> Result<(i32, String)> {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    Ok((
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    ))
}

fn git_ok(repo: &Path, args: &[&str]) -> Result<String> {
    let (c, out) = git(repo, args)?;
    if c != 0 {
        return Err(format!("git {} failed (exit {c})", args.join(" ")));
    }
    Ok(out)
}

fn hex(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

/// `.atto` files of a commit: path -> blob sha.
fn atto_blobs(repo: &Path, commit: &str) -> Result<BTreeMap<String, String>> {
    let out = git_ok(repo, &["ls-tree", "-r", "--full-tree", commit])?;
    let mut m = BTreeMap::new();
    for line in out.lines() {
        // <mode> SP <type> SP <sha> TAB <path>
        let Some((meta, path)) = line.split_once('\t') else {
            continue;
        };
        let parts: Vec<&str> = meta.split(' ').collect();
        if parts.len() == 3 && parts[1] == "blob" && path.ends_with(".atto") {
            m.insert(path.to_string(), parts[2].to_string());
        }
    }
    Ok(m)
}

struct Facts {
    unit: Unit,
    text: String,
    source: String,
}

fn facts_for(
    opts: &PrOptions,
    version: &str,
    path: &str,
    blob: &str,
    scratch: &Path,
) -> Result<Facts> {
    let key = hex(format!("{blob}\0{path}\0{version}").as_bytes());
    let cached = opts.cache.join(format!("{key}.jsonl"));
    let text = if cached.exists() {
        std::fs::read_to_string(&cached).map_err(err)?
    } else {
        let o = Command::new("git")
            .arg("-C")
            .arg(&opts.repo)
            .args(["cat-file", "blob", blob])
            .output()
            .map_err(err)?;
        if !o.status.success() {
            return Err(format!("cannot read blob {blob} ({path})"));
        }
        let dir = scratch.join(&key);
        let src = dir.join(path);
        std::fs::create_dir_all(src.parent().unwrap_or(&dir)).map_err(err)?;
        std::fs::write(&src, &o.stdout).map_err(err)?;
        let out = dir.join("facts.jsonl");
        let r = Command::new(&opts.attoc)
            .current_dir(&dir)
            .arg("--check")
            .arg(path)
            .arg("--index")
            .arg(&out)
            .arg("--index-unit")
            .arg(path)
            .output()
            .map_err(|e| format!("attoc: {e}"))?;
        if !out.exists() {
            return Err(format!(
                "{path}: attoc wrote no facts: {}",
                String::from_utf8_lossy(&r.stderr).trim()
            ));
        }
        let t = std::fs::read_to_string(&out).map_err(err)?;
        std::fs::create_dir_all(&opts.cache).map_err(err)?;
        std::fs::write(&cached, &t).map_err(err)?;
        t
    };
    let o = Command::new("git")
        .arg("-C")
        .arg(&opts.repo)
        .args(["cat-file", "blob", blob])
        .output()
        .map_err(err)?;
    let source = String::from_utf8_lossy(&o.stdout).into_owned();
    Ok(Facts {
        unit: crate::facts::parse(&text)?,
        text,
        source,
    })
}

/// Per-function summary used for diffing.
#[derive(Clone, Debug, PartialEq)]
struct FnSummary {
    qname: String,
    arity: i64,
    ret: String,
    coverage: String,
    fingerprint: String,
    calls: BTreeSet<String>,
    guards: Vec<String>,
    flows: BTreeSet<String>,
}

fn summarize(unit: &Unit, source: &str) -> BTreeMap<String, FnSummary> {
    let lines: Vec<&str> = source.lines().collect();
    let mut spans: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut out: BTreeMap<String, FnSummary> = BTreeMap::new();
    for r in &unit.records {
        let kind = r["kind"].as_str().unwrap_or("");
        if kind == "function" {
            let id = r["id"].as_str().unwrap_or("").to_string();
            spans.insert(
                id.clone(),
                (
                    r["line"].as_u64().unwrap_or(0) as usize,
                    r["end_line"].as_u64().unwrap_or(0) as usize,
                ),
            );
            out.insert(
                id.clone(),
                FnSummary {
                    qname: r["qname"].as_str().unwrap_or("").into(),
                    arity: r["arity"].as_i64().unwrap_or(0),
                    ret: r["ret"].as_str().unwrap_or("").into(),
                    coverage: r["coverage"].as_str().unwrap_or("").into(),
                    fingerprint: String::new(),
                    calls: BTreeSet::new(),
                    guards: Vec::new(),
                    flows: BTreeSet::new(),
                },
            );
            by.entry(id).or_default().push(crate::parity::canonical(r));
            continue;
        }
        let f = r["fn"].as_str().unwrap_or("").to_string();
        by.entry(f.clone())
            .or_default()
            .push(crate::parity::canonical(r));
        if let Some(s) = out.get_mut(&f) {
            match kind {
                "call" => {
                    s.calls.insert(r["callee"].as_str().unwrap_or("").into());
                }
                "guard" => s.guards.push(format!(
                    "{}:{}",
                    r["form"].as_str().unwrap_or(""),
                    r["text"].as_str().unwrap_or("")
                )),
                "flow" => {
                    s.flows.insert(format!(
                        "{} <-{}- {}",
                        r["dst"].as_str().unwrap_or(""),
                        r["rel"].as_str().unwrap_or(""),
                        r["src"].as_str().unwrap_or("")
                    ));
                }
                _ => {}
            }
        }
    }
    for (id, mut recs) in by {
        // Facts carry no literal values, so the function's whitespace-normalized
        // source span is part of its fingerprint (`return 10` -> `return 20`).
        if let Some((a, b)) = spans.get(&id) {
            if *a > 0 && *b >= *a {
                let body: Vec<String> = lines
                    .iter()
                    .skip(a - 1)
                    .take(b - a + 2)
                    .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                    .collect();
                recs.push(format!("source:{}", body.join("\n")));
            }
        }
        recs.sort();
        if let Some(s) = out.get_mut(&id) {
            s.fingerprint = hex(recs.join("\n").as_bytes());
        }
    }
    out
}

type Side = BTreeMap<String, (String, BTreeMap<String, FnSummary>, Facts)>; // path -> (blob, fns, facts)

fn side(opts: &PrOptions, version: &str, commit: &str, scratch: &Path) -> Result<Side> {
    let mut s = Side::new();
    for (path, blob) in atto_blobs(&opts.repo, commit)? {
        let f = facts_for(opts, version, &path, &blob, scratch)?;
        s.insert(path, (blob, summarize(&f.unit, &f.source), f));
    }
    Ok(s)
}

/// Function-level diff `from -> to` (keys `unit::fn`).
fn diff(from: &Side, to: &Side) -> Value {
    let flat = |s: &Side| -> BTreeMap<String, FnSummary> {
        s.iter()
            .flat_map(|(p, (_, fns, _))| {
                fns.iter()
                    .map(move |(k, v)| (format!("{p}::{k}"), v.clone()))
            })
            .collect()
    };
    let (a, b) = (flat(from), flat(to));
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();
    let mut signature_changed = Vec::new();
    for (k, v) in &b {
        match a.get(k) {
            None => {
                let unit = k.split("::").next().unwrap_or("");
                // same qname, different arity in the same unit = signature change
                if let Some((old, _)) = a.iter().find(|(ok, ov)| {
                    ok.starts_with(&format!("{unit}::"))
                        && ov.qname == v.qname
                        && !b.contains_key(*ok)
                }) {
                    signature_changed.push(json!({"from": old, "to": k}));
                }
                added.push(json!({"fn": k, "calls": v.calls, "coverage": v.coverage}));
            }
            Some(o) if o.fingerprint != v.fingerprint => {
                let calls_added: Vec<&String> = v.calls.difference(&o.calls).collect();
                let calls_removed: Vec<&String> = o.calls.difference(&v.calls).collect();
                let flows_added: Vec<&String> = v.flows.difference(&o.flows).take(20).collect();
                let flows_removed: Vec<&String> = o.flows.difference(&v.flows).take(20).collect();
                modified.push(json!({"fn": k,
                    "return_type": if o.ret != v.ret { json!({"from": o.ret, "to": v.ret}) } else { Value::Null },
                    "calls_added": calls_added, "calls_removed": calls_removed,
                    "guards": if o.guards != v.guards { json!({"from": o.guards, "to": v.guards}) } else { Value::Null },
                    "lineage_added": flows_added, "lineage_removed": flows_removed,
                    "coverage": v.coverage}));
            }
            _ => {}
        }
    }
    for k in a.keys() {
        if !b.contains_key(k) {
            removed.push(json!(k));
        }
    }
    json!({"added": added, "removed": removed, "modified": modified, "signature_changed": signature_changed})
}

fn keys(v: &Value, field: &str) -> BTreeSet<String> {
    v[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            x.get("fn")
                .and_then(Value::as_str)
                .or_else(|| x.as_str())
                .map(str::to_string)
        })
        .collect()
}

fn calls_added(v: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for m in v["modified"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(v["added"].as_array().into_iter().flatten())
    {
        let f = m["fn"].as_str().unwrap_or("");
        let unit = f.split("::").next().unwrap_or("");
        let list = m
            .get("calls_added")
            .or_else(|| m.get("calls"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for c in list.iter().filter_map(Value::as_str) {
            let q = if c.starts_with("builtin:") || c.contains("::") {
                c.to_string()
            } else {
                format!("{unit}::{c}")
            };
            out.push((f.to_string(), q));
        }
    }
    out
}

pub fn analyze(opts: &PrOptions) -> Result<Value> {
    for r in [&opts.base, &opts.head] {
        if !valid_ref(r) {
            return Err(format!("invalid git ref '{r}'"));
        }
    }
    let base = git_ok(
        &opts.repo,
        &[
            "rev-parse",
            "--verify",
            &format!("{}^{{commit}}", opts.base),
        ],
    )?
    .trim()
    .to_string();
    let head = git_ok(
        &opts.repo,
        &[
            "rev-parse",
            "--verify",
            &format!("{}^{{commit}}", opts.head),
        ],
    )?
    .trim()
    .to_string();
    let mb = git_ok(&opts.repo, &["merge-base", &base, &head])?
        .trim()
        .to_string();
    let scratch = std::env::temp_dir().join(format!(
        "atto-index-pr-{}-{}",
        std::process::id(),
        &head[..12.min(head.len())]
    ));
    std::fs::create_dir_all(&scratch).map_err(err)?;
    let version = crate::update::attoc_version(&opts.attoc, &scratch, None)?.compiler_version;
    let result = (|| -> Result<Value> {
        let s_mb = side(opts, &version, &mb, &scratch)?;
        let s_base = side(opts, &version, &base, &scratch)?;
        let s_head = side(opts, &version, &head, &scratch)?;
        let head_changes = diff(&s_mb, &s_head);
        let base_changes = diff(&s_mb, &s_base);

        // Impact: transitive callers in the head tree of everything the PR modified.
        let mut store = crate::store::Store::open_memory()?;
        for (_, _, f) in s_head.values() {
            crate::ingest::replace_unit(&mut store, &f.unit, None, 0, 0)?;
        }
        let ix = crate::query::Index::new(&store.conn);
        let mut impact = Vec::new();
        for k in keys(&head_changes, "modified") {
            if let Ok(t) = ix.call_tree(&k, true, opts.impact_depth, 100) {
                impact.push(json!({"fn": k, "callers": t["edges"]}));
            }
        }

        // Textual conflicts (no worktree changes).
        let (code, mt) = git(
            &opts.repo,
            &[
                "merge-tree",
                "--write-tree",
                "--name-only",
                "--no-messages",
                &base,
                &head,
            ],
        )?;
        let conflicted: Vec<String> = if code == 1 {
            mt.lines()
                .skip(1)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        let fns_in = |changes: &Value, file: &str| -> Vec<String> {
            ["added", "removed", "modified"]
                .iter()
                .flat_map(|f| keys(changes, f))
                .filter(|k| k.starts_with(&format!("{file}::")))
                .collect()
        };
        let textual: Vec<Value> = conflicted
            .iter()
            .map(|f| {
                json!({"file": f,
            "head_changed": fns_in(&head_changes, f), "base_changed": fns_in(&base_changes, f)})
            })
            .collect();

        // Semantic conflicts.
        let changed = |c: &Value| -> BTreeSet<String> {
            ["added", "removed", "modified"]
                .iter()
                .flat_map(|f| keys(c, f))
                .collect()
        };
        let (hc, bc) = (changed(&head_changes), changed(&base_changes));
        let mut semantic = Vec::new();
        for k in hc.intersection(&bc) {
            let identical = s_head_fp(&s_head, k) == s_head_fp(&s_base, k);
            semantic.push(json!({"kind": "both_sides_changed", "fn": k, "identical_result": identical,
                "why": if identical { "both sides made the same change" } else { "the function changed on both sides; a textual merge can silently drop or combine logic" }}));
        }
        let gone = |c: &Value| -> BTreeSet<String> {
            let mut s = keys(c, "removed");
            for x in c["signature_changed"].as_array().into_iter().flatten() {
                if let Some(f) = x["from"].as_str() {
                    s.insert(f.into());
                }
            }
            s
        };
        let (base_gone, head_gone) = (gone(&base_changes), gone(&head_changes));
        let base_modified = keys(&base_changes, "modified");
        let head_modified = keys(&head_changes, "modified");
        for (caller, callee) in calls_added(&head_changes) {
            if base_gone.contains(&callee) {
                semantic.push(json!({"kind": "call_to_removed_or_resignatured", "caller": caller, "callee": callee, "side": "head",
                    "why": "the PR adds a call to a function that the base branch removed or re-signatured since the merge base; a clean textual merge will not compile or will call the wrong overload"}));
            } else if base_modified.contains(&callee) {
                semantic.push(json!({"kind": "new_caller_of_changed_behavior", "caller": caller, "callee": callee, "side": "head",
                    "why": "the PR adds a call to a function whose body changed on the base branch; check the PR's assumptions against the new behavior"}));
            }
        }
        for (caller, callee) in calls_added(&base_changes) {
            if head_gone.contains(&callee) {
                semantic.push(json!({"kind": "call_to_removed_or_resignatured", "caller": caller, "callee": callee, "side": "base",
                    "why": "the base branch adds a call to a function this PR removes or re-signatures"}));
            } else if head_modified.contains(&callee) {
                semantic.push(json!({"kind": "new_caller_of_changed_behavior", "caller": caller, "callee": callee, "side": "base",
                    "why": "the base branch adds a call to a function whose body this PR changes"}));
            }
        }

        let rejected: Vec<Value> = s_head
            .iter()
            .filter(|(_, (_, _, f))| f.unit.outcome == "rejected")
            .map(|(p, (_, _, f))| json!({"unit": p, "diagnostic": f.unit.diagnostic}))
            .collect();
        let coverage = match &opts.runtime {
            Some(db) => coverage(db, &s_head, &head_changes)?,
            None => {
                json!({"available": false, "note": "pass --runtime .atto/index/runtime.sqlite (atto coverage) for changed-code coverage"})
            }
        };
        let n = |v: &Value, f: &str| v[f].as_array().map_or(0, Vec::len);
        let mut summary = vec![format!(
            "head vs merge-base: +{} -{} ~{} functions ({} signature changes)",
            n(&head_changes, "added"),
            n(&head_changes, "removed"),
            n(&head_changes, "modified"),
            n(&head_changes, "signature_changed")
        )];
        summary.push(format!(
            "base moved since merge-base: +{} -{} ~{} functions",
            n(&base_changes, "added"),
            n(&base_changes, "removed"),
            n(&base_changes, "modified")
        ));
        summary.push(format!(
            "textual conflicts: {} file(s); semantic conflicts: {}",
            textual.len(),
            semantic.len()
        ));
        if !rejected.is_empty() {
            summary.push(format!(
                "{} head unit(s) rejected by the compiler (facts partial)",
                rejected.len()
            ));
        }
        Ok(json!({
            "base": {"ref": opts.base, "commit": base}, "head": {"ref": opts.head, "commit": head}, "merge_base": mb,
            "compiler_version": version, "summary": summary,
            "head_changes": head_changes, "base_changes": base_changes, "impact": impact,
            "textual_conflicts": textual, "semantic_conflicts": semantic,
            "rejected_head_units": rejected, "coverage": coverage,
            "freshness": "facts were compiled from the exact git blobs of these three commits (cached by blob sha)",
        }))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn s_head_fp(s: &Side, key: &str) -> Option<String> {
    let (unit, f) = key.split_once("::")?;
    s.get(unit)
        .and_then(|(_, fns, _)| fns.get(f))
        .map(|x| x.fingerprint.clone())
}

/// (map_id, static_manifest_sha256, semantic_id, kind, line, covered)
type SiteRow = (String, Option<String>, String, String, i64, i64);

/// Uncovered sites of changed head functions, from a map bound to the exact head facts.
fn coverage(db: &Path, head: &Side, changes: &Value) -> Result<Value> {
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(err)?;
    conn.execute_batch("PRAGMA query_only=ON;").map_err(err)?;
    let mut per_fn = Vec::new();
    let mut stale = Vec::new();
    let mut unmeasured = Vec::new();
    let changed: BTreeSet<String> = ["added", "modified"]
        .iter()
        .flat_map(|f| keys(changes, f))
        .collect();
    for k in &changed {
        let Some((unit, f)) = k.split_once("::") else {
            continue;
        };
        let Some((_, _, facts)) = head.get(unit) else {
            continue;
        };
        let digest = hex(facts.text.as_bytes());
        let pat = format!("{unit}::{f}@%");
        let mut st = conn.prepare("SELECT s.map_id, m.static_manifest_sha256 manifest, s.semantic_id, s.kind, s.line, s.covered
            FROM cov_index_sites_v1 s JOIN cov_index_maps_v1 m ON m.map_id = s.map_id WHERE s.semantic_id LIKE ?1").map_err(err)?;
        let rows: Vec<SiteRow> = st
            .query_map([&pat], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?;
        let exact: Vec<&SiteRow> = rows
            .iter()
            .filter(|r| r.1.as_deref() == Some(digest.as_str()))
            .collect();
        if exact.is_empty() {
            if rows.is_empty() {
                unmeasured.push(k.clone());
            } else {
                stale.push(json!({"fn": k, "maps": rows.iter().map(|r| r.0.clone()).collect::<BTreeSet<_>>()}));
            }
            continue;
        }
        let uncovered: Vec<Value> = exact
            .iter()
            .filter(|r| r.5 == 0)
            .map(|r| json!({"site": r.2, "kind": r.3, "line": r.4}))
            .collect();
        let total = exact.len();
        per_fn.push(json!({"fn": k, "sites": total, "uncovered": uncovered, "fully_covered": uncovered.is_empty()}));
    }
    Ok(
        json!({"available": true, "changed_functions": per_fn, "stale_evidence": stale, "no_evidence": unmeasured,
        "rule": "only maps whose static_manifest_sha256 equals the head unit's facts digest count; stale or missing evidence is never covered"}),
    )
}
