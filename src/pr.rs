//! PR-scoped semantic analysis: `atto index pr --base REF --head REF`.
//!
//! For one pull request (or any two commits), fresh compiler facts are
//! produced for three trees read straight from git objects, so the worktree
//! is never touched: the merge base, the base tip and the head tip. Facts
//! are cached by (blob sha, unit path, compiler identity and executable digest), so a re-run only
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
//! * `coverage`: legacy runtime path is unverified; use the exact-map
//!   candidate binding API. Never infer coverage from a path alone.
//!
//! Every function key is `unit::qname/arity`. Units the compiler rejected
//! are listed; their functions are `partial`, never silently skipped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use crate::compiler_watchdog::{supervise, COMPILER_DEADLINE};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::facts::Unit;
use crate::update::ScratchDir;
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

// Trusted isolated object store only: local Git configuration, custom merge
// drivers, alternates and grafts are not a sandbox boundary.
pub(crate) fn git_command(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("-C")
        .arg(repo);
    cmd
}

fn git(repo: &Path, args: &[&str]) -> Result<(i32, String)> {
    let mut cmd = git_command(repo);
    cmd.args(args);
    let o = crate::process::run_bounded(
        &mut cmd,
        crate::process::GIT_TIMEOUT,
        Some(crate::process::DEFAULT_STDOUT_LIMIT),
        crate::process::STDERR_LIMIT,
    )
    .map_err(|e| format!("git: {e}"))?;
    Ok((o.code.unwrap_or(-1), o.stdout_string()?))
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

fn resolve_compiler(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() || path.components().count() > 1 {
        return path.canonicalize().map_err(err);
    }
    for dir in std::env::split_paths(&std::env::var_os("PATH").ok_or("PATH is not set")?) {
        let p = dir.join(path);
        if p.is_file() {
            return p.canonicalize().map_err(err);
        }
        #[cfg(windows)]
        if p.with_extension("exe").is_file() {
            return p.with_extension("exe").canonicalize().map_err(err);
        }
    }
    Err("compiler not found; supply --attoc".into())
}

fn compiler_digest(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("compiler must be a regular file".into());
    }
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "atto-index-pr-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(err)?
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(err)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cache_key(blob: &str, path: &str, identity: &Unit, binary: &str) -> String {
    hex(json!([
        "closed-pr-facts-v2",
        blob,
        path,
        identity.compiler,
        identity.compiler_version,
        identity.compiler_git_sha,
        binary
    ])
    .to_string()
    .as_bytes())
}

fn validate_facts(text: &str, source: &str, path: &str, identity: &Unit) -> Result<Unit> {
    let unit = crate::facts::parse(text)?;
    if unit.path != path
        || unit.sha256 != hex(source.as_bytes())
        || unit.compiler != identity.compiler
        || unit.compiler_version != identity.compiler_version
        || unit.compiler_git_sha != identity.compiler_git_sha
    {
        return Err(format!(
            "{path}: facts do not match source or compiler identity"
        ));
    }
    Ok(unit)
}

fn valid_blob_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Source paths are joined below the private scratch directory and passed to
/// the compiler. Only relative, traversal-free `.atto` paths are admitted.
fn safe_repo_path(path: &str) -> bool {
    if path.is_empty()
        || path.len() > 4096
        || path.starts_with('-')
        || path.contains("//")
        || !path.ends_with(".atto")
    {
        return false;
    }
    if path
        .chars()
        .any(|c| c.is_control() || c == '\\' || c == ':')
    {
        return false;
    }
    path.split('/')
        .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// `.atto` files of a commit: path -> blob sha.
fn atto_blobs(repo: &Path, commit: &str) -> Result<BTreeMap<String, String>> {
    let out = git_ok(repo, &["ls-tree", "-r", "-z", "--full-tree", commit])?;
    if !out.is_empty() && !out.ends_with('\0') {
        return Err("unterminated Git tree inventory".into());
    }
    let mut m = BTreeMap::new();
    for line in out.split_terminator('\0') {
        // <mode> SP <type> SP <sha> TAB <path>
        let Some((meta, path)) = line.split_once('\t') else {
            return Err("malformed Git tree inventory".into());
        };
        let parts: Vec<&str> = meta.split(' ').collect();
        if parts.len() != 3 {
            return Err("invalid git tree record".into());
        }
        if matches!(parts[0], "120000" | "160000") || parts[1] == "commit" {
            return Err("closed PR profile rejects symlinks and gitlinks".into());
        }
        if path.ends_with(".atto") {
            crate::facts::validate_unit_path(path)?;
            if !safe_repo_path(path)
                || parts[1] != "blob"
                || !matches!(parts[0], "100644" | "100755")
                || !valid_blob_sha(parts[2])
            {
                return Err(format!("{path:?}: unsupported source tree entry"));
            }
            if m.len() >= UNIT_LIMIT || !valid_oid(parts[2]) || m.insert(path.to_string(), parts[2].to_string()).is_some() {
                return Err("invalid or duplicate Git blob identity".into());
            }
        }
    }
    Ok(m)
}

const PR_PROBE_SOURCE: &str = "fnc main(): int {\n  return 0;\n}\n";

fn pr_compiler_probe(compiler: &Path, scratch: &Path) -> Result<Unit> {
    let probe = scratch.join("probe.atto");
    let out = scratch.join("probe.jsonl");
    std::fs::write(&probe, PR_PROBE_SOURCE).map_err(err)?;
    let mut cmd = Command::new(compiler);
    cmd.current_dir(scratch).arg("--check").arg("probe.atto")
        .arg("--index").arg(&out).arg("--index-unit").arg("probe.atto");
    let (status, _) = supervise(&mut cmd, COMPILER_DEADLINE)?;
    if status.code() != Some(0) {
        return Err("PR compiler identity probe rejected".into());
    }
    let unit = crate::facts::parse(&read_pr_facts(&out)?)?;
    if unit.outcome != "accepted" || unit.diagnostic.is_some()
        || unit.path != "probe.atto" || unit.sha256 != hex(PR_PROBE_SOURCE.as_bytes())
        || unit.compiler.trim().is_empty() || unit.compiler_version.trim().is_empty()
        || !unit.records.iter().any(|r| r["kind"] == "function" && r["qname"] == "main") {
        return Err("PR compiler identity probe source or declaration mismatch".into());
    }
    Ok(unit)
}

const SOURCE_LIMIT: usize = 16 * 1024 * 1024;
const FACTS_LIMIT: usize = 64 * 1024 * 1024;
const SIDE_BYTES_LIMIT: usize = 256 * 1024 * 1024;
const UNIT_LIMIT: usize = 10_000;

fn checked_budget(used: usize, next: usize, limit: usize) -> Result<usize> {
    used.checked_add(next).filter(|n| *n <= limit)
        .ok_or_else(|| "PR input byte budget exceeded".into())
}

fn read_pr_facts(path: &Path) -> Result<String> {
    use std::io::Read;
    if !std::fs::symlink_metadata(path).map_err(err)?.file_type().is_file() {
        return Err("expected regular non-symlink facts file".into());
    }
    let file = std::fs::File::open(path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("expected regular facts file".into());
    }
    let mut data = Vec::new();
    file.take((FACTS_LIMIT + 1) as u64).read_to_end(&mut data).map_err(err)?;
    checked_budget(0, data.len(), FACTS_LIMIT)?;
    String::from_utf8(data).map_err(err)
}

struct Facts {
    unit: Unit,
    source: String,
    fact_bytes: usize,
}

fn facts_for(
    opts: &PrOptions,
    compiler: &Path,
    identity: &Unit,
    binary: &str,
    path: &str,
    blob: &str,
    scratch: &Path,
) -> Result<Facts> {
    if !safe_repo_path(path) || !valid_blob_sha(blob) {
        return Err("invalid source tree path or blob id".into());
    }
    // Read and verify the source even on cache hits. A blob-keyed filename
    // alone is not evidence that its contents belong to this compiler input.
    let mut cat = git_command(&opts.repo);
    cat.args(["cat-file", "blob", blob]);
    let o = crate::process::run_bounded(
        &mut cat,
        crate::process::GIT_TIMEOUT,
        Some(crate::update::SOURCE_LIMIT),
        crate::process::STDERR_LIMIT,
    )
    .map_err(|e| format!("{path}: {e}"))?;
    if o.code != Some(0) {
        return Err(format!("cannot read blob {blob} ({path})"));
    }
    let source = o.stdout_string().map_err(|e| format!("{path}: {e}"))?;
    if source.starts_with("version https://git-lfs.github.com/spec/v1\n") {
        return Err(format!("source blob is an unresolved LFS pointer ({path})"));
    }
    let key = cache_key(blob, path, identity, binary);
    let cached = opts.cache.join(format!("{key}.jsonl"));
    if cached.exists() {
        let text = crate::update::read_text_bounded(&cached, crate::update::FACTS_LIMIT)?;
        let unit = validate_facts(&text, &source, path, identity)?;
        return Ok(Facts { unit, source, fact_bytes: text.len() });
    }

    let dir = scratch.join(&key);
    let src = dir.join(path);
    std::fs::create_dir_all(src.parent().unwrap_or(&dir)).map_err(err)?;
    std::fs::write(&src, source.as_bytes()).map_err(err)?;
    let out = dir.join("facts.jsonl");
    let mut compile = Command::new(compiler);
    compile
        .current_dir(&dir)
        .arg("--check")
        .arg(path)
        .arg("--index")
        .arg(&out)
        .arg("--index-unit")
        .arg(path);
    let r = crate::process::run_bounded(
        &mut compile,
        crate::process::COMPILER_TIMEOUT,
        None,
        crate::process::STDERR_LIMIT,
    )
    .map_err(|e| format!("attoc: {e}"))?;
    if !out.exists() {
        return Err(format!(
            "{path}: attoc wrote no facts: {}",
            r.stderr_lossy()
        ));
    }
    let text = crate::update::read_text_bounded(&out, crate::update::FACTS_LIMIT)?;
    let unit = validate_facts(&text, &source, path, identity)?;
    let expected = if unit.outcome == "accepted" { 0 } else { 1 };
    if r.code != Some(expected) {
        return Err(format!("{path}: compiler exit does not match fact outcome"));
    }
    if compiler_digest(compiler)? != binary {
        return Err("compiler changed during PR analysis; retry".into());
    }
    crate::store::create_private_dir_all(&opts.cache)?;
    // Publish the complete validated cache record atomically on the same
    // filesystem; an interrupted write must not become a cache hit.
    let tmp = opts.cache.join(format!(
        ".{key}.{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let published = (|| -> Result<()> {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp).map_err(err)?;
        f.write_all(text.as_bytes()).map_err(err)?;
        f.sync_all().map_err(err)?;
        drop(f);
        std::fs::rename(&tmp, &cached).map_err(err)
    })();
    if published.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    published?;
    Ok(Facts { unit, source, fact_bytes: text.len() })
}

/// Git uses exit 1 for conflicts and for some errors. A conflict is only
/// admitted when the command emits a tree OID and a nonempty path inventory.
fn merge_paths(code: i32, output: &str) -> Result<Vec<String>> {
    if !matches!(code, 0 | 1) || !output.ends_with('\0') {
        return Err(format!(
            "git merge-tree failed (exit {code}); conflict status unknown"
        ));
    }
    let mut fields = output.split_terminator('\0');
    let oid = fields.next().unwrap_or_default();
    if !valid_oid(oid) {
        return Err("git merge-tree did not return a tree identity".into());
    }
    let paths: Vec<String> = fields.map(str::to_owned).collect();
    if paths.iter().any(String::is_empty) || (code == 0) != paths.is_empty() {
        return Err("git merge-tree returned inconsistent conflict inventory".into());
    }
    Ok(paths)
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
        // Facts carry no literal values, so the function's raw approximate
        // source span is part of its fingerprint (`return 10` -> `return 20`).
        if let Some((a, b)) = spans.get(&id) {
            if *a > 0 && *b >= *a {
                let body: Vec<String> = lines
                    .iter()
                    .skip(a - 1)
                    .take(b - a + 2)
                    .map(|l| (*l).to_owned())
                    .collect();
                recs.push(format!("source:{}", body.join("\n")));
            }
        }
        recs.sort();
        if let Some(s) = out.get_mut(&id) {
            s.fingerprint = hex(json!(recs).to_string().as_bytes());
        }
    }
    out
}

type Side = BTreeMap<String, (String, BTreeMap<String, FnSummary>, Facts)>; // path -> (blob, fns, facts)

fn side(
    opts: &PrOptions,
    compiler: &Path,
    identity: &Unit,
    binary: &str,
    commit: &str,
    scratch: &Path,
) -> Result<Side> {
    let mut s = Side::new();
    let mut bytes = 0usize;
    for (path, blob) in atto_blobs(&opts.repo, commit)? {
        let f = facts_for(opts, compiler, identity, binary, &path, &blob, scratch)?;
        bytes = checked_budget(bytes, f.source.len(), SIDE_BYTES_LIMIT)?;
        bytes = checked_budget(bytes, f.fact_bytes, SIDE_BYTES_LIMIT)?;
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

// Facts-v1 lacks exact body spans and full dependency inventories; seed all
// declared functions in edited units, including units removed from either side.
fn unit_seeds(old: &Side, new: &Side) -> BTreeSet<String> {
    let mut roots = BTreeSet::new();
    for path in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        let a = old.get(path);
        let b = new.get(path);
        if a.map(|x| &x.0) == b.map(|x| &x.0) {
            continue;
        }
        for (_, functions, _) in a.into_iter().chain(b) {
            for key in functions.keys() {
                roots.insert(format!("{path}::{key}"));
            }
        }
    }
    roots
}

fn reverse_closure(
    roots: &BTreeSet<String>,
    reverse: &BTreeMap<String, BTreeSet<String>>,
    limit: usize,
) -> Result<BTreeSet<String>> {
    if roots.len() > limit {
        return Err("PR impact root budget exceeded".into());
    }
    let mut seen = roots.clone();
    let mut pending: std::collections::VecDeque<_> = roots.iter().cloned().collect();
    while let Some(target) = pending.pop_front() {
        if let Some(callers) = reverse.get(&target) {
            for caller in callers {
                if seen.insert(caller.clone()) {
                    if seen.len() > limit {
                        return Err("PR impact node budget exceeded".into());
                    }
                    pending.push_back(caller.clone());
                }
            }
        }
    }
    Ok(seen)
}

fn conservative_impact(ancestor: &Side, base: &Side, head: &Side, candidate: Option<&Side>) -> Result<Value> {
    let mut roots = unit_seeds(ancestor, base);
    roots.extend(unit_seeds(ancestor, head));
    if let Some(m) = candidate {
        roots.extend(unit_seeds(base, m));
        roots.extend(unit_seeds(head, m));
    }
    let mut reverse: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut incomplete_units = BTreeSet::new();
    let mut unresolved_edges = 0usize;
    let mut edge_count = 0usize;
    for side in [ancestor, base, head].into_iter().chain(candidate) {
        for (path, (_, functions, facts)) in side {
            if facts.unit.outcome != "accepted"
                || functions.is_empty()
                || functions.values().any(|f| f.coverage != "full")
            {
                incomplete_units.insert(path.clone());
            }
            for record in &facts.unit.records {
                if record["kind"] != "call" {
                    continue;
                }
                if record["certainty"] != "EXACT" {
                    unresolved_edges += 1;
                    incomplete_units.insert(path.clone());
                }
                let caller = record["fn"].as_str().ok_or("missing call owner")?;
                let callee = record["callee"].as_str().ok_or("missing callee")?;
                if callee.starts_with("builtin:") {
                    continue;
                }
                let target = if callee.contains("::") {
                    callee.to_owned()
                } else {
                    format!("{path}::{callee}")
                };
                if !functions.contains_key(caller) {
                    return Err("undeclared call owner".into());
                }
                if !functions.contains_key(callee) {
                    incomplete_units.insert(path.clone());
                }
                if reverse
                    .entry(target)
                    .or_default()
                    .insert(format!("{path}::{caller}"))
                {
                    edge_count += 1;
                    if edge_count > 200_000 {
                        return Err("PR impact edge budget exceeded".into());
                    }
                }
            }
        }
    }
    let affected = reverse_closure(&roots, &reverse, 100_000)?;
    Ok(json!({"seed_functions":roots,"affected_functions":affected,
        "incomplete_units":incomplete_units,"non_exact_call_records":unresolved_edges,
        "scope":if candidate.is_some() {"reverse reachability over declared ancestor/base/head/candidate calls; changed-unit seeds from both parents and ancestor"} else {"reverse reachability over declared ancestor/base/head calls; conservative changed-unit seeds"},
        "candidate_included":candidate.is_some(),
        "test_selection":"unknown_full_suite_required","complete":false,"merge_eligible":false}))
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

pub(crate) fn valid_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn unique_merge_base(output: &str, size: usize) -> Result<String> {
    let mut lines = output.lines();
    let value = lines.next().ok_or("no merge base")?;
    if lines.next().is_some() || value.len() != size || !valid_oid(value) {
        return Err("ambiguous or invalid merge base; PR analysis unsupported".into());
    }
    Ok(value.to_owned())
}

// Candidate submission uses raw commit headers, not revision expressions or
// ancestry reachability. A matching parent list is not a semantic proof.
fn resolution_tree_from_headers(raw: &str, base: &str, head: &str) -> Result<String> {
    let (header, _) = raw.split_once("\n\n").ok_or("invalid resolution commit header")?;
    let trees: Vec<_> = header.lines().filter_map(|l| l.strip_prefix("tree ")).collect();
    let parents: Vec<_> = header.lines().filter_map(|l| l.strip_prefix("parent ")).collect();
    if base == head || parents.as_slice() != [base, head] || trees.len() != 1
        || !valid_oid(trees[0]) || trees[0].len() != base.len() {
        return Err("resolution must have exactly the ordered base and head parents and a valid tree".into());
    }
    Ok(trees[0].to_owned())
}

fn choose_candidate(repo: &Path, base: &str, head: &str, merge_code: i32,
                    merge_output: &str, resolution: Option<&str>) -> Result<Option<String>> {
    merge_paths(merge_code, merge_output)?;
    let automatic = merge_output.split('\0').next().ok_or("missing merge tree")?;
    if automatic.len() != base.len() || git_ok(repo, &["cat-file", "-t", automatic])?.trim() != "tree" {
        return Err("invalid Git merge tree".into());
    }
    let Some(commit) = resolution else {
        return Ok(if merge_code == 0 { Some(automatic.to_owned()) } else { None });
    };
    if !valid_oid(commit) || commit.len() != base.len()
        || git_ok(repo, &["cat-file", "-t", commit])?.trim() != "commit" {
        return Err("full resolution commit OID required".into());
    }
    let tree = resolution_tree_from_headers(&git_ok(repo, &["cat-file", "commit", commit])?, base, head)?;
    if git_ok(repo, &["cat-file", "-t", &tree])?.trim() != "tree" {
        return Err("missing resolution tree".into());
    }
    if merge_code == 0 && tree != automatic {
        return Err("clean merge override is outside the resolution profile".into());
    }
    Ok(Some(tree))
}

/// Backward-compatible branch-only preview; does not analyze an integrated tree.
pub fn analyze(opts: &PrOptions) -> Result<Value> {
    analyze_inner(opts, false, None, None)
}

/// Local pinned analysis: no remote fetch. Compiler and Git object store
/// must be trusted. A conflict without a submitted resolution has no candidate.
pub fn analyze_pinned(opts: &PrOptions, resolution: Option<&str>) -> Result<Value> {
    analyze_pinned_to_db(opts, resolution, None)
}

pub fn analyze_pinned_to_db(opts: &PrOptions, resolution: Option<&str>, destination: Option<&Path>) -> Result<Value> {
    if !valid_oid(&opts.base) || !valid_oid(&opts.head) || opts.base.len() != opts.head.len()
        || resolution.is_some_and(|r| !valid_oid(r) || r.len() != opts.base.len()) {
        return Err("full same-format Git commit OIDs required".into());
    }
    analyze_inner(opts, true, resolution, destination)
}

// Stage a self-contained DB on the destination filesystem. Only a complete
// analysis can publish it, and hard_link never replaces an existing entry.
// Operator owns the destination directory; concurrent hostile filesystem
// mutation is outside this profile. No claim of power-loss durability.
struct CandidateDb {
    dir: PathBuf,
    destination: PathBuf,
}
impl CandidateDb {
    fn new(destination: &Path) -> Result<Self> {
        let name = destination.file_name().ok_or("candidate DB must name a file")?;
        let parent = destination.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let parent = parent.canonicalize().map_err(err)?;
        let destination = parent.join(name);
        if destination.to_str().is_none() { return Err("candidate database path must be UTF-8".into()); }
        Self::check_destination(&destination)?;
        let dir = parent.join(format!(".atto-pr-db-{}-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(err)?.as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)] {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(err)?;
        Ok(Self { dir, destination })
    }
    fn check_destination(path: &Path) -> Result<()> {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            match std::fs::symlink_metadata(PathBuf::from(name)) {
                Ok(_) => return Err("candidate DB destination or sidecar already exists".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(err(e)),
            }
        }
        Ok(())
    }
    fn path(&self) -> PathBuf { self.dir.join("candidate.sqlite") }
    fn build(&self, side: &Side) -> Result<Value> {
        if side.is_empty() || side.values().any(|(_,_,f)| f.unit.outcome != "accepted") {
            return Err("cannot publish empty or rejected candidate index".into());
        }
        let path = self.path();
        let mut store = crate::store::Store::open(&path)?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(err)?;
        }
        for (_,_,f) in side.values() {
            crate::ingest::replace_unit(&mut store, &f.unit, Some(&f.source), 0, 0)?;
        }
        let receipt = crate::coverage::pr_snapshot(&store)?;
        // A hard-linked SQLite file must not depend on an unlinked WAL.
        let mode: String = store.conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)).map_err(err)?;
        if !mode.eq_ignore_ascii_case("delete") { return Err("cannot seal candidate SQLite journal".into()); }
        let integrity: String = store.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(err)?;
        if integrity != "ok" { return Err("candidate SQLite integrity check failed".into()); }
        store.conn.close().map_err(|(_,e)|err(e))?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut name=path.as_os_str().to_os_string(); name.push(suffix);
            match std::fs::symlink_metadata(PathBuf::from(name)) {
                Ok(_) => return Err("unsealed candidate SQLite sidecar".into()),
                Err(e) if e.kind()==std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(err(e)),
            }
        }
        let sealed=crate::store::Store::open_readonly(&path)?;
        if crate::coverage::pr_snapshot(&sealed)? != receipt {
            return Err("sealed candidate snapshot changed".into());
        }
        drop(sealed);
        std::fs::File::open(&path).map_err(err)?.sync_all().map_err(err)?;
        Ok(receipt)
    }
    fn publish(&self) -> Result<()> {
        Self::check_destination(&self.destination)?;
        std::fs::hard_link(self.path(), &self.destination).map_err(err)
    }
}
impl Drop for CandidateDb {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

fn analyze_inner(opts: &PrOptions, include_candidate: bool, resolution: Option<&str>, destination: Option<&Path>) -> Result<Value> {
    if git_ok(&opts.repo, &["rev-parse", "--is-shallow-repository"])?.trim() != "false" {
        return Err("shallow Git history is insufficient for PR analysis".into());
    }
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
    if !valid_oid(&base) || !valid_oid(&head) || base.len() != head.len() {
        return Err("invalid resolved commit identity".into());
    }
    let mb = unique_merge_base(
        &git_ok(&opts.repo, &["merge-base", "--all", &base, &head])?,
        base.len(),
    )?;
    if include_candidate && (base != opts.base || head != opts.head) {
        return Err("pinned inputs must identify commits directly".into());
    }
    let (code, mt) = git(&opts.repo, &["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", &base, &head])?;
    let conflicted = merge_paths(code, &mt)?;
    let candidate_tree = if include_candidate {
        choose_candidate(&opts.repo, &base, &head, code, &mt, resolution)?
    } else { None };
    if destination.is_some() && candidate_tree.is_none() {
        return Err("cannot publish unresolved candidate index".into());
    }
    let staged = destination.map(CandidateDb::new).transpose()?;
    let scratch = ScratchDir::new("atto-index-pr")?;
    let scratch = scratch.path();
    let compiler = resolve_compiler(&opts.attoc)?;
    let binary = compiler_digest(&compiler)?;
    let identity = pr_compiler_probe(&compiler, scratch)?;
    let impact_depth = opts.impact_depth.clamp(1, 64);
    (|| -> Result<Value> {
        let s_mb = side(opts, &compiler, &identity, &binary, &mb, scratch)?;
        let s_base = side(opts, &compiler, &identity, &binary, &base, scratch)?;
        let s_head = side(opts, &compiler, &identity, &binary, &head, scratch)?;
        let s_candidate = candidate_tree.as_deref().map(|tree|
            side(opts, &compiler, &identity, &binary, tree, scratch)).transpose()?;
        if compiler_digest(&compiler)? != binary {
            return Err("compiler changed during PR analysis; retry".into());
        }
        let head_changes = diff(&s_mb, &s_head);
        let base_changes = diff(&s_mb, &s_base);
        let conservative = conservative_impact(&s_mb, &s_base, &s_head, s_candidate.as_ref())?;
        let candidate = match (&candidate_tree, &s_candidate) {
            (Some(tree), Some(m)) => {
                // Reuse native ingestion and snapshot receipt algorithms; do not
                // independently reimplement canonical fact/manifest hashing.
                let receipt = match &staged {
                    Some(db) => db.build(m)?,
                    None => candidate_static_receipt(m)?,
                };
                json!({
                "status":"analyzed_declared_facts", "tree":tree, "resolution_commit":resolution,
                "requires_resolution_review":resolution.is_some(), "static_receipt":receipt,
                "static_database":staged.as_ref().map(|db|db.destination.to_string_lossy().into_owned()),
                "base_to_candidate":diff(&s_base,m),
                "head_to_candidate":diff(&s_head,m), "ancestor_to_candidate":diff(&s_mb,m),
                "rejected_units":m.iter().filter(|(_,(_,_,f))|f.unit.outcome=="rejected")
                    .map(|(p,(_,_,f))|json!({"unit":p,"diagnostic":f.unit.diagnostic})).collect::<Vec<_>>(),
                "merge_eligible":false
            })},
            _ => json!({"status":if include_candidate {"unresolved_conflict"} else {"not_requested"},
                "tree":null,"merge_eligible":false})
        };

        // Impact: transitive callers in the head tree of everything the PR modified.
        let mut store = crate::store::Store::open_memory()?;
        for (_, _, f) in s_head.values() {
            crate::ingest::replace_unit(&mut store, &f.unit, None, 0, 0)?;
        }
        let ix = crate::query::Index::new(&store.conn);
        let mut impact = Vec::new();
        for k in ["added", "modified"]
            .iter()
            .flat_map(|field| keys(&head_changes, field))
            .collect::<BTreeSet<_>>()
        {
            if let Ok(t) = ix.call_tree(&k, true, impact_depth, 100) {
                impact.push(json!({"fn": k, "callers": t["edges"], "truncated":t["truncated"], "partial_coverage":t["partial_coverage"]}));
            }
        }

        // Textual conflicts (no worktree changes).
        // Textual conflict inventory was pinned before compiler execution.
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
            semantic.push(json!({"kind": "both_sides_changed", "fn": k, "same_declared_fingerprint": identical,
                "requires_review":true,"why": "both sides changed the function; declared fingerprint equality is not semantic equivalence"}));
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
                semantic.push(json!({"kind": "call_to_removed_or_resignatured", "requires_review":true, "caller": caller, "callee": callee, "side": "head",
                    "why": "the PR adds a call to a function that the base branch removed or re-signatured since the merge base; a clean textual merge may fail to compile or may resolve a different overload; inspect the candidate"}));
            } else if base_modified.contains(&callee) {
                semantic.push(json!({"kind": "new_caller_of_changed_behavior", "requires_review":true, "caller": caller, "callee": callee, "side": "head",
                    "why": "the PR adds a call to a function whose body changed on the base branch; check the PR's assumptions against the new behavior"}));
            }
        }
        for (caller, callee) in calls_added(&base_changes) {
            if head_gone.contains(&callee) {
                semantic.push(json!({"kind": "call_to_removed_or_resignatured", "requires_review":true, "caller": caller, "callee": callee, "side": "base",
                    "why": "the base branch adds a call to a function this PR removes or re-signatures"}));
            } else if head_modified.contains(&callee) {
                semantic.push(json!({"kind": "new_caller_of_changed_behavior", "requires_review":true, "caller": caller, "callee": callee, "side": "base",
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
        let report = json!({
            "base": {"ref": opts.base, "commit": base}, "head": {"ref": opts.head, "commit": head}, "merge_base": mb,
            "compiler_version": identity.compiler_version, "compiler_binary_sha256": binary, "summary": summary,
            "head_changes": head_changes, "base_changes": base_changes, "impact": impact,
            "conservative_impact":conservative,"candidate":candidate,"merge_eligible":false,
            "function_diff_scope":"declared facts and approximate raw source spans; unchanged hints do not establish semantic equivalence",
            "textual_conflicts": textual, "semantic_conflicts": semantic,
            "rejected_head_units": rejected, "coverage": coverage,
            "freshness": "facts from pinned Git objects; cache headers validated against source and compiler identity; trusted cache required; no remote freshness or semantic completeness claim",
        });
        if let Some(db) = &staged { db.publish()?; }
        Ok(report)
    })()
}

// Rejected or empty candidate inventories cannot produce a static snapshot
// usable by the coverage bridge. Preserve diagnostic analysis without a receipt.
fn candidate_static_receipt(side: &Side) -> Result<Value> {
    if side.is_empty() || side.values().any(|(_,_,f)| f.unit.outcome != "accepted") {
        return Ok(Value::Null);
    }
    let mut store = crate::store::Store::open_memory()?;
    for (_,_,f) in side.values() {
        crate::ingest::replace_unit(&mut store, &f.unit, None, 0, 0)?;
    }
    crate::coverage::pr_snapshot(&store)
}

fn s_head_fp(s: &Side, key: &str) -> Option<String> {
    let (unit, f) = key.split_once("::")?;
    s.get(unit)
        .and_then(|(_, fns, _)| fns.get(f))
        .map(|x| x.fingerprint.clone())
}

/// Legacy runtime path has no independently pinned map/build identity.
/// A JSONL hash is not the static manifest digest; never combine maps or
/// infer site correspondence by wildcard matching. Use the separate
/// exact-map candidate binding API until this route accepts pinned evidence.
fn coverage(_db: &Path, _head: &Side, _changes: &Value) -> Result<Value> {
    Ok(json!({"available":false,"status":"not_verified",
        "note":"runtime path alone is insufficient; use exact map/tree/manifest binding",
        "merge_eligible":false}))
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn merge_tree_exit_one_requires_a_real_conflict_inventory() {
        let oid = "a".repeat(40);
        assert!(merge_paths(1, "").is_err());
        assert!(merge_paths(1, &format!("{oid}\0")).is_err());
        assert!(merge_paths(2, &format!("{oid}\0")).is_err());
        assert!(merge_paths(0, &format!("{oid}\0file.atto\0")).is_err());
        assert!(merge_paths(0, &format!("{oid}\0")).unwrap().is_empty());
        assert_eq!(
            merge_paths(1, &format!("{oid}\0file\nname.atto\0")).unwrap(),
            vec!["file\nname.atto"]
        );
    }

    #[test]
    fn ambiguous_or_invalid_merge_bases_are_rejected() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        assert_eq!(unique_merge_base(&format!("{a}\n"), 40).unwrap(), a);
        assert!(unique_merge_base(&format!("{a}\n{b}\n"), 40).is_err());
        assert!(unique_merge_base("", 40).is_err());
        assert!(unique_merge_base(&"A".repeat(40), 40).is_err());
        assert!(unique_merge_base(&"a".repeat(64), 40).is_err());
    }

    #[test]
    fn checked_input_budget_boundaries() {
        assert_eq!(checked_budget(2, 3, 5).unwrap(), 5);
        assert!(checked_budget(2, 4, 5).is_err());
        assert!(checked_budget(usize::MAX, 1, usize::MAX).is_err());
        assert!(checked_budget(0, SOURCE_LIMIT+1, SOURCE_LIMIT).is_err());
        assert!(checked_budget(0, FACTS_LIMIT+1, FACTS_LIMIT).is_err());
    }

    #[test]
    fn source_tree_paths_and_blob_ids_are_strictly_validated() {
        let oid = "a".repeat(40);
        assert!(valid_blob_sha(&oid));
        assert!(valid_blob_sha(&"b".repeat(64)));
        assert!(!valid_blob_sha(&oid.to_uppercase()));
        assert!(!valid_blob_sha("--help"));
        assert!(!valid_blob_sha(&"a".repeat(39)));
        assert!(safe_repo_path("src/pay.atto"));
        assert!(safe_repo_path("a/b-c_d/e.atto"));
        for bad in [
            "",
            "../x.atto",
            "a/../../x.atto",
            "a/./b.atto",
            "/abs.atto",
            "C:/x.atto",
            "a\\b.atto",
            "-x.atto",
            "src/pay.atto.txt",
            "src//pay.atto",
            "src/pay\n.atto",
        ] {
            assert!(!safe_repo_path(bad), "{bad:?}");
        }
    }

    #[test]
    fn cache_identity_includes_binary_and_source_path() {
        let identity = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        let a = cache_key("blob", "src/pay.atto", &identity, "binary-a");
        assert_ne!(a, cache_key("blob", "src/pay.atto", &identity, "binary-b"));
        assert_ne!(
            a,
            cache_key("blob", "src/other.atto", &identity, "binary-a")
        );
        assert_ne!(
            a,
            cache_key("other-blob", "src/pay.atto", &identity, "binary-a")
        );
    }

    #[test]
    fn cached_facts_must_match_source_and_producer() {
        let text = include_str!("../tests/fixtures/pay.jsonl");
        let source = include_str!("../tests/fixtures/src/pay.atto");
        let mut identity = crate::facts::parse(text).unwrap();
        assert!(validate_facts(text, source, "src/pay.atto", &identity).is_ok());
        assert!(validate_facts(text, "edited source", "src/pay.atto", &identity).is_err());
        assert!(validate_facts(text, source, "src/other.atto", &identity).is_err());
        identity.compiler_version.push_str("-different");
        assert!(validate_facts(text, source, "src/pay.atto", &identity).is_err());
    }
}

#[cfg(test)]
mod conservative_impact_tests {
    use super::*;
    #[test]
    fn raw_literal_whitespace_changes_fingerprint() {
        let unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        let a = summarize(&unit, "fnc f() { return \"a b\"; }");
        let b = summarize(&unit, "fnc f() { return \"a  b\"; }");
        assert!(a
            .iter()
            .any(|(k, v)| b.get(k).is_some_and(|w| v.fingerprint != w.fingerprint)));
    }
    #[test]
    fn removed_edges_and_cycles_remain_relevant() {
        let roots = BTreeSet::from(["deleted".to_string()]);
        let reverse = BTreeMap::from([
            ("deleted".into(), BTreeSet::from(["caller".into()])),
            ("caller".into(), BTreeSet::from(["top".into()])),
            ("top".into(), BTreeSet::from(["caller".into()])),
        ]);
        assert_eq!(
            reverse_closure(&roots, &reverse, 3).unwrap(),
            BTreeSet::from(["deleted".into(), "caller".into(), "top".into()])
        );
        assert!(reverse_closure(&roots, &reverse, 2).is_err());
    }
}

#[cfg(test)]
mod resolution_impact_tests {
    use super::*;
    #[test]
    fn ordered_raw_parent_headers_and_tree_identity() {
        let a="a".repeat(40); let b="b".repeat(40); let t="c".repeat(40);
        let raw=format!("tree {t}\nparent {a}\nparent {b}\nauthor x\n\nmessage\nparent {t}");
        assert_eq!(resolution_tree_from_headers(&raw,&a,&b).unwrap(),t);
        assert!(resolution_tree_from_headers(&raw,&b,&a).is_err());
        assert!(resolution_tree_from_headers(&raw,&a,&a).is_err());
        assert!(resolution_tree_from_headers(&format!("tree {t}\nparent {a}\n\n"),&a,&b).is_err());
        assert!(resolution_tree_from_headers(&format!("tree {t}\nparent {a}\nparent {b}\nparent {t}\n\n"),&a,&b).is_err());
    }

    #[test]
    fn candidate_only_callers_are_not_lost() {
        let root=BTreeSet::from(["changed".to_string()]);
        let prior=BTreeMap::from([("changed".into(),BTreeSet::from(["old".into()]))]);
        let mut union=prior.clone();
        union.entry("changed".into()).or_default().insert("candidate".into());
        union.entry("candidate".into()).or_default().insert("top".into());
        assert_eq!(reverse_closure(&root,&prior,10).unwrap().len(),2);
        assert_eq!(reverse_closure(&root,&union,10).unwrap(),
            BTreeSet::from(["changed".into(),"old".into(),"candidate".into(),"top".into()]));
    }
}

#[cfg(test)]
mod candidate_receipt_tests {
    use super::*;
    #[test]
    fn candidate_receipt_matches_persisted_native_snapshot() {
        let unit=crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        let source=include_str!("../tests/fixtures/src/pay.atto").to_owned();
        let mut side=Side::new();
        side.insert(unit.path.clone(),("blob".into(),summarize(&unit,&source),
            Facts{unit:unit.clone(),source:source.clone(),fact_bytes:0}));
        let mut store=crate::store::Store::open_memory().unwrap();
        crate::ingest::replace_unit(&mut store,&unit,Some(&source),0,0).unwrap();
        assert_eq!(candidate_static_receipt(&side).unwrap(),crate::coverage::pr_snapshot(&store).unwrap());
        assert!(candidate_static_receipt(&Side::new()).unwrap().is_null());
        side.values_mut().next().unwrap().2.unit.outcome="rejected".into();
        assert!(candidate_static_receipt(&side).unwrap().is_null());
    }
}

#[cfg(test)]
mod candidate_db_tests {
    use super::*;
    #[test]
    fn staged_db_is_sealed_and_never_clobbers() {
        let scratch=Scratch::new().unwrap();
        let dest=scratch.0.join("out.sqlite");
        let unit=crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        let source=include_str!("../tests/fixtures/src/pay.atto").to_owned();
        let mut side=Side::new();
        side.insert(unit.path.clone(),("blob".into(),summarize(&unit,&source),
            Facts{unit,source,fact_bytes:0}));
        let db=CandidateDb::new(&dest).unwrap();
        assert!(!dest.exists());
        let receipt=db.build(&side).unwrap();
        assert_eq!(receipt,candidate_static_receipt(&side).unwrap());
        assert!(!dest.exists());
        std::fs::write(&dest,b"existing").unwrap();
        assert!(db.publish().is_err());
        assert_eq!(std::fs::read(&dest).unwrap(),b"existing");
        std::fs::remove_file(&dest).unwrap();
        db.publish().unwrap();
        drop(db);
        let read=crate::store::Store::open_readonly(&dest).unwrap();
        assert_eq!(receipt,crate::coverage::pr_snapshot(&read).unwrap());
        assert!(CandidateDb::new(&dest).is_err());
    }
    #[test]
    fn stage_drop_and_stale_sidecar_leave_no_publication() {
        let scratch=Scratch::new().unwrap();
        let dest=scratch.0.join("out.sqlite");
        let db=CandidateDb::new(&dest).unwrap();
        let path=db.dir.clone();
        assert!(db.build(&Side::new()).is_err());
        drop(db);
        assert!(!path.exists() && !dest.exists());
        std::fs::write(scratch.0.join("out.sqlite-wal"),b"stale").unwrap();
        assert!(CandidateDb::new(&dest).is_err());
    }
}
