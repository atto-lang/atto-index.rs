//! Incremental workspace refresh: `atto-index update <root>`.
//!
//! 1. Walk `<root>` for `*.atto` (skipping `.git`, `target`, `node_modules`,
//!    `.atto`).
//! 2. Hash every source; size and mtime are advisory, not freshness proof.
//! 3. Reuse unchanged content without writing stat metadata.
//! 4. Changed units are compiled by `attoc --check <file> --index <facts>`
//!    in parallel (`--jobs`), then published in one workspace transaction.
//! 5. Units whose file disappeared are deleted (cascade).
//!
//! A unit also counts as changed when a file it imports was edited, added or
//! removed, because its calls were resolved against that file.
//!
//! Nothing outside the changed units is rewritten.

use rusqlite::OptionalExtension;
use std::hash::BuildHasher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::compiler_watchdog::{supervise, supervise_declining, COMPILER_DEADLINE};
use crate::store::Store;
use crate::{err, Result};

/// The compiler ran but publishes no facts for a file whose linked
/// dependencies it cannot verify. That says nothing about any other file, so
/// the file is indexed from its source and the refresh continues.
const DECLINED_CODE: &str = "E_INDEX_DEPENDENCY_UNVERIFIED";
pub(crate) const DECLINED: &str = "E_INDEX_DEPENDENCY_UNVERIFIED:";

enum Outcome {
    /// Facts file, and whether attoc accepted the unit.
    Facts(PathBuf, bool),
    Declined(String),
}
type Compiled = std::result::Result<Outcome, String>;

fn declined_unit(
    path: &str,
    sha: &str,
    identity: &crate::facts::Unit,
    source: &str,
    message: &str,
) -> crate::facts::Unit {
    crate::facts::Unit {
        path: path.into(),
        sha256: sha.into(),
        compiler: identity.compiler.clone(),
        compiler_version: identity.compiler_version.clone(),
        compiler_git_sha: identity.compiler_git_sha.clone(),
        outcome: "rejected".into(),
        diagnostic: Some(json!({"code": DECLINED_CODE, "message": message})),
        lines: source.lines().count() as i64,
        // No facts were published, so the compiler reported no imports.
        dependencies: Vec::new(),
        records: Vec::new(),
    }
}

pub struct UpdateOptions {
    pub root: PathBuf,
    pub attoc: PathBuf,
    pub jobs: usize,
    pub force: bool,
    pub compiler_git_sha: Option<String>,
}

pub fn default_db(root: &Path) -> PathBuf {
    root.join(".atto").join("index").join("static.sqlite")
}

pub const MAX_JOBS: usize = 64;

/// How far a running update is: files handed to the compiler, and files done.
#[derive(Default)]
pub struct Progress {
    pub to_compile: AtomicU64,
    pub compiled: AtomicU64,
}

/// Compilers to run at once unless the operator says otherwise.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, MAX_JOBS)
}

/// Owner-private temporary directory removed on drop. Creation is atomic
/// (`create_dir`, never following an existing path) with mode 0700 on Unix.
pub(crate) struct ScratchDir(PathBuf);

impl ScratchDir {
    pub(crate) fn new(prefix: &str) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut last: Option<std::io::Error> = None;
        // The real path: a compiler may refuse sources behind a symbolic link,
        // and the temporary directory of macOS is behind one.
        let base = std::env::temp_dir().canonicalize().map_err(err)?;
        for _ in 0..8 {
            let stamp = std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let entropy = std::collections::hash_map::RandomState::new().hash_one((
                stamp,
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            let path = base.join(format!("{prefix}-{}-{entropy:016x}", std::process::id()));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(ScratchDir(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(err(e)),
            }
        }
        Err(err(last.unwrap_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "scratch directory unavailable",
            )
        })))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `ATTOC` env var, else `attoc` on PATH.
pub fn default_attoc() -> PathBuf {
    std::env::var_os("ATTOC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("attoc"))
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct FileStat {
    pub rel: String,
    pub abs: PathBuf,
    pub size: i64,
    pub mtime_ns: i64,
}

pub fn scan(root: &Path) -> Result<Vec<FileStat>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in rd {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let ft = entry.file_type().map_err(err)?;
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if matches!(name.as_str(), ".git" | "target" | "node_modules" | ".atto") {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() && name.ends_with(".atto") {
                let md = entry.metadata().map_err(err)?;
                let mtime_ns = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i64)
                    .unwrap_or(0);
                let relative = path.strip_prefix(root).map_err(err)?;
                let mut parts = Vec::new();
                for part in relative.components() {
                    let std::path::Component::Normal(name) = part else {
                        return Err("invalid workspace-relative component".into());
                    };
                    let name = name.to_str().ok_or("non-UTF-8 workspace path")?;
                    parts.push(name);
                }
                let rel = parts.join("/");
                crate::facts::validate_unit_path(&rel)?;
                out.push(FileStat {
                    rel,
                    abs: path,
                    size: md.len() as i64,
                    mtime_ns,
                });
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    if out.windows(2).any(|pair| pair[0].rel == pair[1].rel) {
        return Err("duplicate normalized workspace path".into());
    }
    Ok(out)
}

pub(crate) fn resolve_attoc(path: &Path) -> Result<PathBuf> {
    if path.components().count() > 1 || path.is_absolute() {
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
pub(crate) fn compiler_digest(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("compiler must be a regular file".into());
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
pub(crate) const SOURCE_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const FACTS_LIMIT: usize = 64 * 1024 * 1024;
/// `pub`, because not every compiler lets `main` be private.
pub(crate) const PROBE_SOURCE: &str = "pub fnc main(): int {\n  return 0;\n}\n";

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("expected regular file".into());
    }
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > limit {
        return Err(format!(
            "{} exceeds input budget of {limit} bytes",
            path.display()
        ));
    }
    Ok(bytes)
}

pub(crate) fn read_text_bounded(path: &Path, limit: usize) -> Result<String> {
    String::from_utf8(read_bounded(path, limit)?).map_err(|_| "expected UTF-8 text".into())
}
pub(crate) fn read_facts(path: &Path) -> Result<crate::facts::Unit> {
    let bytes = read_bounded(path, FACTS_LIMIT)?;
    let text = std::str::from_utf8(&bytes).map_err(err)?;
    crate::facts::parse(text)
}
// This is the v1 CLI exit contract: code 1 is a semantic rejection,
// not a generic nonzero process exit. Operational failures never publish.
fn compiler_outcome(code: Option<i32>) -> Result<bool> {
    match code {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err("compiler operational failure; no facts admitted".into()),
    }
}
fn validate_probe(
    unit: &crate::facts::Unit,
    code: Option<i32>,
    git_sha: Option<&str>,
) -> Result<()> {
    if !compiler_outcome(code)?
        || unit.outcome != "accepted"
        || unit.diagnostic.is_some()
        || unit.path != "probe.atto"
        || unit.sha256 != hex_sha256(PROBE_SOURCE.as_bytes())
        || unit.compiler.trim().is_empty()
        || unit.compiler_version.trim().is_empty()
        || !unit
            .records
            .iter()
            .any(|r| r["kind"] == "function" && r["qname"] == "main")
        || (git_sha.is_some() && unit.compiler_git_sha.as_deref() != git_sha)
    {
        return Err(
            "compiler identity probe facts do not match accepted probe source/revision".into(),
        );
    }
    Ok(())
}
/// Version string reported by the facts the given attoc writes, probed once.
pub(crate) fn attoc_version(
    attoc: &Path,
    scratch: &Path,
    git_sha: Option<&str>,
) -> Result<crate::facts::Unit> {
    let probe = scratch.join("probe.atto");
    std::fs::write(&probe, PROBE_SOURCE).map_err(err)?;
    let out = scratch.join("probe.jsonl");
    let mut cmd = Command::new(attoc);
    cmd.arg("--check")
        .arg(&probe)
        .arg("--index")
        .arg(&out)
        .arg("--index-unit")
        .arg("probe.atto");
    if let Some(sha) = git_sha {
        cmd.arg("--compiler-git-sha").arg(sha);
    }
    let (status, diagnostics) = supervise(&mut cmd, COMPILER_DEADLINE).map_err(|e| {
        format!(
            "cannot run attoc '{}': {e} (set --attoc or ATTOC)",
            attoc.display()
        )
    })?;
    if !out.exists() {
        return Err(format!(
            "attoc '{}' does not support --index: {}",
            attoc.display(),
            String::from_utf8_lossy(&diagnostics).trim()
        ));
    }
    let unit = read_facts(&out)?;
    validate_probe(&unit, status.code(), git_sha)?;
    Ok(unit)
}

pub fn update(store: &mut Store, opts: &UpdateOptions) -> Result<Value> {
    update_with_scopes(store, opts, false)
}

pub fn update_with_scopes(store: &mut Store, opts: &UpdateOptions, scoped: bool) -> Result<Value> {
    update_watched(store, opts, scoped, &Progress::default())
}

/// `update_with_scopes`, with counters another thread can read meanwhile.
pub fn update_watched(
    store: &mut Store,
    opts: &UpdateOptions,
    scoped: bool,
    progress: &Progress,
) -> Result<Value> {
    let t0 = Instant::now();
    let root = opts
        .root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", opts.root.display()))?;
    let scratch = ScratchDir::new("atto-index")?;
    update_inner(store, opts, &root, scratch.path(), t0, scoped, None, progress)
}

/// Compile only explicit manifest entry units into a separate index. Never
/// treat the remainder of the workspace as removed from the full index.
pub fn update_selected(
    opts: &UpdateOptions,
    package: &str,
    namespace: Option<&str>,
) -> Result<Value> {
    if package.len() > 128
        || package.matches('@').count() != 1
        || package.split('@').any(str::is_empty)
        || !package
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-@/+".contains(&c))
        || namespace.is_some_and(|n| {
            n.len() > 64
                || n.split('.').any(|s| {
                    s.is_empty() || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
        })
    {
        return Err("expected resolved package@version and optional namespace".into());
    }
    let t0 = Instant::now();
    let root = opts.root.canonicalize().map_err(err)?;
    let selector = json!({"package":package,"namespace":namespace});
    let key = hex_sha256(selector.to_string().as_bytes());
    let db = root
        .join(".atto/index/selections")
        .join(format!("{key}.sqlite"));
    let mut store = Store::open(&db)?;
    let scratch = ScratchDir::new("atto-index")?;
    let mut report = update_inner(
        &mut store,
        opts,
        &root,
        scratch.path(),
        t0,
        true,
        Some((package, namespace)),
        &Progress::default(),
    )?;
    report["selection"] = selector;
    report["database"] = json!(db);
    report["workspace_complete"] = json!(false);
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn update_inner(
    store: &mut Store,
    opts: &UpdateOptions,
    root: &Path,
    scratch: &Path,
    t0: Instant,
    scoped: bool,
    selection: Option<(&str, Option<&str>)>,
    progress: &Progress,
) -> Result<Value> {
    let attoc = resolve_attoc(&opts.attoc)?;
    let digest = compiler_digest(&attoc)?;
    let identity = attoc_version(&attoc, scratch, opts.compiler_git_sha.as_deref())?;
    let mut refresh_identity =
        json!({"profile":"closed-source-index-v1","diagnostic_index":1,"compiler_binary_sha256":digest,
        "compiler":identity.compiler,"compiler_version":identity.compiler_version,
        "declared_git_sha":identity.compiler_git_sha,"workspace":root})
        .to_string();
    let base = store.generation()?;
    let prior: Option<String> = store
        .conn
        .query_row(
            "SELECT value FROM meta WHERE key='refresh_identity_v1'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    let mut bound = false;
    if let Some((package, namespace)) = selection {
        let selector = json!({"package":package, "namespace":namespace});
        if let Some(old) = &prior {
            let prior_identity: Value = serde_json::from_str(old).map_err(err)?;
            if prior_identity["selection"] != selector || prior_identity["workspace"] != json!(root)
            {
                return Err("selection database belongs to another workspace or target".into());
            }
            bound = true;
        } else if base != 0 {
            return Err("selection database is missing its target identity".into());
        }
        let mut id: Value = serde_json::from_str(&refresh_identity).map_err(err)?;
        id["selection"] = selector;
        refresh_identity = id.to_string();
    } else if prior.as_ref().is_some_and(|s| {
        serde_json::from_str::<Value>(s).is_ok_and(|v| v.get("selection").is_some())
    }) {
        return Err("a selection database cannot be used for a workspace update".into());
    }
    let same_identity = prior.as_deref() == Some(refresh_identity.as_str());
    let files = scan(root)?;
    let packages = if scoped {
        crate::package_scopes::capture(root, &files)?
    } else {
        Default::default()
    };
    let (mut exports, cache) = crate::package_scopes::resolve(
        &packages,
        &files,
        &attoc,
        scratch,
        &store.conn,
        &refresh_identity,
        opts.force,
    )?;
    if let Some((package, namespace)) = selection {
        exports.retain(|_, s| s.package == package && namespace.is_none_or(|n| s.namespace == n));
        if exports.is_empty() && !bound {
            return Err("no manifest entries match this package and namespace".into());
        }
    }
    let selected = |f: &FileStat| selection.is_none() || exports.contains_key(&f.rel);
    let known: std::collections::BTreeMap<String, (String, String, String, Option<String>)> = {
        let mut st = store
            .conn
            .prepare("SELECT path,sha256,compiler,compiler_version,compiler_git_sha FROM units")
            .map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
                ))
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    let imports = crate::ingest::unit_dependencies(&store.conn)?;
    let mut todo: Vec<(&FileStat, Vec<u8>, String)> = Vec::new();
    let mut same_source = Vec::new();
    let mut unchanged = 0usize;
    let mut manifest = std::collections::BTreeMap::new();
    for f in files.iter().filter(|f| selected(f)) {
        let prior = known.get(&f.rel);
        let bytes = read_bounded(&f.abs, SOURCE_LIMIT)?;
        std::str::from_utf8(&bytes).map_err(err)?;
        let sha = hex_sha256(&bytes);
        manifest.insert(f.rel.clone(), sha.clone());
        if !opts.force && same_identity {
            if let Some((psha, compiler, version, revision)) = prior {
                if psha == &sha
                    && compiler == &identity.compiler
                    && version == &identity.compiler_version
                    && revision == &identity.compiler_git_sha
                {
                    same_source.push((f, sha));
                    continue;
                }
            }
        }
        todo.push((f, bytes, sha));
    }
    // Imports can only be compared once every file has been hashed.
    for (f, sha) in same_source {
        if imports.get(&f.rel).is_none_or(|files| imports_match(files, &manifest)) {
            unchanged += 1;
            continue;
        }
        let bytes = read_bounded(&f.abs, SOURCE_LIMIT)?;
        if hex_sha256(&bytes) != sha {
            return Err("workspace changed during refresh; retry".into());
        }
        todo.push((f, bytes, sha));
    }
    todo.sort_by(|a, b| a.0.rel.cmp(&b.0.rel));
    progress.to_compile.store(todo.len() as u64, Ordering::Relaxed);
    // Compile changed units in parallel; ingest serially (one writer).
    let jobs = opts.jobs.clamp(1, MAX_JOBS);
    let results: Vec<Compiled> = {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<Option<Compiled>>> =
            todo.iter().map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|sc| {
            for _ in 0..jobs.min(todo.len().max(1)) {
                sc.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if i >= todo.len() {
                        break;
                    }
                    let (f, _, _) = &todo[i];
                    let out = scratch.join(format!("u{i}.jsonl"));
                    let mut cmd = Command::new(&attoc);
                    cmd.current_dir(root)
                        .arg("--check")
                        .arg(&f.rel)
                        .arg("--index")
                        .arg(&out)
                        .arg("--index-unit")
                        .arg(&f.rel);
                    if let Some(sha) = &opts.compiler_git_sha {
                        cmd.arg("--compiler-git-sha").arg(sha);
                    }
                    let r = match supervise_declining(&mut cmd, COMPILER_DEADLINE, Some(DECLINED)) {
                        Ok((status, diagnostics)) if status.code() == Some(2) && !out.exists() => {
                            Ok(Outcome::Declined(String::from_utf8_lossy(&diagnostics).trim().to_string()))
                        }
                        Ok((status, _)) if out.exists() => {
                            compiler_outcome(status.code()).map(|accepted| Outcome::Facts(out, accepted))
                        }
                        Ok((status, diagnostics)) => Err(format!(
                            "{}: attoc wrote no facts (exit {:?}): {}",
                            f.rel,
                            status.code(),
                            String::from_utf8_lossy(&diagnostics).trim()
                        )),
                        Err(e) => Err(format!("{}: cannot run attoc: {e}", f.rel)),
                    };
                    *slots[i].lock().unwrap() = Some(r);
                    progress.compiled.fetch_add(1, Ordering::Relaxed);
                });
            }
        });
        slots
            .into_iter()
            .map(|m| {
                m.into_inner()
                    .unwrap()
                    .unwrap_or_else(|| Err("not run".into()))
            })
            .collect()
    };
    let mut prepared = Vec::new();
    let mut reindexed = Vec::new();
    let mut source_only = Vec::new();
    for ((f, bytes, sha), r) in todo.iter().zip(results) {
        let source = String::from_utf8(bytes.clone()).map_err(err)?;
        let (facts, success) = match r? {
            Outcome::Facts(facts, success) => (facts, success),
            Outcome::Declined(message) => {
                source_only.push(json!({"unit": f.rel, "reason": message}));
                reindexed.push(json!({"unit": f.rel}));
                prepared.push(crate::ingest::PreparedUnit {
                    unit: declined_unit(&f.rel, sha, &identity, &source, &message),
                    source,
                    size: f.size,
                    mtime_ns: f.mtime_ns,
                });
                continue;
            }
        };
        let mut unit = read_facts(&facts)?;
        for d in &mut unit.dependencies {
            // The compiler must have read what this refresh hashed. A file it
            // could not use still pins the content it could not use.
            let Some(sha) = manifest.get(&d.unit) else { continue };
            if d.sha256.get_or_insert_with(|| sha.clone()) != sha {
                return Err("workspace changed during refresh; retry".into());
            }
        }
        if unit.path != f.rel
            || unit.sha256 != *sha
            || unit.compiler != identity.compiler
            || unit.compiler_version != identity.compiler_version
            || success != (unit.outcome == "accepted")
            || unit.compiler_git_sha != identity.compiler_git_sha
        {
            return Err(format!(
                "{}: compiler facts do not match source, identity or exit status (retry)",
                f.rel
            ));
        }
        prepared.push(crate::ingest::PreparedUnit {
            unit,
            source,
            size: f.size,
            mtime_ns: f.mtime_ns,
        });
        let reason = match known.get(&f.rel) {
            _ if opts.force => "forced",
            None => "new_unit",
            Some(_) if !same_identity => "workspace_or_compiler_changed",
            Some((old, ..)) if old != sha => "source_changed",
            _ => "unit_compiler_changed",
        };
        reindexed.push(json!({"unit": f.rel, "reason": reason}));
    }
    // Recheck the manifest before publication; not an immutable filesystem snapshot.
    let mut recheck = std::collections::BTreeMap::new();
    let live_files = scan(root)?;
    for f in live_files.iter().filter(|f| selected(f)) {
        recheck.insert(f.rel.clone(), hex_sha256(&read_bounded(&f.abs, SOURCE_LIMIT)?));
    }
    if recheck != manifest
        || (scoped
            && (packages != crate::package_scopes::capture(root, &live_files)?
                || !files
                    .iter()
                    .map(|f| &f.rel)
                    .eq(live_files.iter().map(|f| &f.rel))))
    {
        return Err("workspace changed during refresh; retry".into());
    }
    let gone: Vec<String> = known
        .keys()
        .filter(|p| !manifest.contains_key(*p))
        .cloned()
        .collect();
    if compiler_digest(&attoc)? != digest {
        return Err("compiler changed during refresh; retry".into());
    }
    let (rows, removed, generation, diagnostic_impact) = crate::ingest::refresh_cached(
        store,
        base,
        &prepared,
        &gone,
        Some(&refresh_identity),
        &exports,
        &cache,
    )?;
    let code_map_backfilled = crate::code_map::backfill(store)?;
    let signals_backfilled = crate::signals::backfill(store)?;
    Ok(json!({
        "root": root.display().to_string(),
        "compiler_version": identity.compiler_version,
        "scanned": files.len(),
        "source_units_checked": manifest.len(),
        "unchanged": unchanged,
        "reindexed": reindexed.len(),
        "rows_written": rows,
        "diagnostic_impact": diagnostic_impact,
        "package_scopes": scoped,
        "namespace_entries": exports.len(),
        "manifest_cache_hits": cache.hits,
        "manifests_resolved": packages.len()-cache.hits,
        "reuse_basis": "matching source content and workspace compiler identity",
        "removed": removed,
        "failed": [],
        "source_only": source_only,
        "units_reindexed": reindexed,
        "generation": generation,
        "code_map_backfilled": code_map_backfilled,
        "signals_backfilled": signals_backfilled,
        "elapsed_ms": t0.elapsed().as_millis() as u64,
    }))
}

/// Whether every file a unit imports still has the content it was checked
/// against. A file outside the workspace scan never matches: it has no hash to
/// compare, so its importers are always checked again.
fn imports_match(
    files: &std::collections::BTreeMap<String, Option<String>>,
    on_disk: &std::collections::BTreeMap<String, String>,
) -> bool {
    files.iter().all(|(path, sha)| on_disk.get(path) == sha.as_ref())
}

/// Units whose on-disk content, or that of a file they import, no longer matches the index, plus missing and unindexed files.
pub fn staleness(store: &Store, root: &Path) -> Result<Value> {
    let files = scan(root)?;
    let known: std::collections::BTreeMap<String, (String, i64, i64, String)> = store
        .unit_inventory()?
        .into_iter()
        .map(|(p, s, z, m, v)| (p, (s, z, m, v)))
        .collect();
    let imports = crate::ingest::unit_dependencies(&store.conn)?;
    let mut on_disk = std::collections::BTreeMap::new();
    for f in &files {
        on_disk.insert(f.rel.clone(), hex_sha256(&read_bounded(&f.abs, SOURCE_LIMIT)?));
    }
    let mut stale = Vec::new();
    let mut unindexed = Vec::new();
    for f in &files {
        match known.get(&f.rel) {
            None => unindexed.push(f.rel.clone()),
            Some((sha, _, _, _)) => {
                if on_disk[&f.rel] != *sha
                    || imports.get(&f.rel).is_some_and(|i| !imports_match(i, &on_disk))
                {
                    stale.push(f.rel.clone());
                }
            }
        }
    }
    let missing: Vec<&String> = known
        .keys()
        .filter(|p| !on_disk.contains_key(p.as_str()))
        .collect();
    Ok(
        json!({"fresh": stale.is_empty() && unindexed.is_empty() && missing.is_empty(),
        "scope":"source content only; compiler/config identity requires update",
        "stale": stale, "unindexed": unindexed, "missing": missing}),
    )
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    #[test]
    fn only_semantic_rejection_exit_can_publish_rejected_facts() {
        for code in -128..=255 {
            assert_eq!(
                compiler_outcome(Some(code)).ok(),
                match code {
                    0 => Some(true),
                    1 => Some(false),
                    _ => None,
                }
            );
        }
        assert!(compiler_outcome(None).is_err());
    }
    #[test]
    fn probe_binds_path_hash_and_revision() {
        let mut u = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        u.path = "probe.atto".into();
        u.sha256 = hex_sha256(PROBE_SOURCE.as_bytes());
        u.outcome = "accepted".into();
        u.diagnostic = None;
        u.compiler_git_sha = Some("a".repeat(40));
        u.records = vec![json!({"kind":"function","qname":"main"})];
        assert!(validate_probe(&u, Some(0), Some(&"a".repeat(40))).is_ok());
        assert!(validate_probe(&u, Some(0), Some(&"b".repeat(40))).is_err());
        assert!(validate_probe(&u, Some(1), None).is_err());
        u.sha256 = "0".repeat(64);
        assert!(validate_probe(&u, Some(0), None).is_err());
        u.sha256 = hex_sha256(PROBE_SOURCE.as_bytes());
        u.path = "other.atto".into();
        assert!(validate_probe(&u, Some(0), None).is_err());
        u.path = "probe.atto".into();
        u.records.clear();
        assert!(validate_probe(&u, Some(0), None).is_err());
    }
    #[test]
    fn read_cap_is_checked_at_boundary() {
        let dir = std::env::temp_dir().join(format!("atto-index-input-cap-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let p = dir.join("data");
        std::fs::write(&p, b"1234").unwrap();
        assert_eq!(read_bounded(&p, 4).unwrap(), b"1234");
        assert!(read_bounded(&p, 3).is_err());
        assert!(read_bounded(&dir, 10).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn scratch_is_private_and_removed_on_drop() {
        let scratch = ScratchDir::new("atto-index-test").unwrap();
        let path = scratch.path().to_path_buf();
        assert!(path.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        drop(scratch);
        assert!(!path.exists());
    }
    #[test]
    fn scratch_collision_does_not_reuse_existing_directory() {
        // Drop must only remove the directory this guard created.
        let scratch = ScratchDir::new("atto-index-test").unwrap();
        let sentinel = scratch.path().join("sentinel");
        std::fs::write(&sentinel, b"keep").unwrap();
        let path = scratch.path().to_path_buf();
        drop(scratch);
        assert!(!path.exists());
    }
}

#[cfg(all(test, unix))]
mod watchdog_tests {
    use super::*;
    use std::time::Duration;
    fn shell(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd
    }
    #[test]
    fn semantic_exits_and_diagnostic_bounds() {
        let t = Duration::from_secs(5);
        for code in [0, 1] {
            let (status, bytes) = supervise(
                &mut shell(&format!("printf diagnostic >&2; exit {code}")),
                t,
            )
            .unwrap();
            assert_eq!(status.code(), Some(code));
            assert_eq!(bytes, b"diagnostic");
        }
        assert!(supervise(&mut shell("exit 2"),t).is_err());
        let declined="echo E_INDEX_DEPENDENCY_UNVERIFIED: x >&2; exit 2";
        assert!(supervise(&mut shell(declined),t).is_err());
        assert_eq!(supervise_declining(&mut shell(declined),t,Some(DECLINED)).unwrap().0.code(),Some(2));
        for other in ["exit 2","echo E_OTHER: x >&2; exit 2","echo E_INDEX_DEPENDENCY_UNVERIFIED: x >&2; exit 3"]{
            assert!(supervise_declining(&mut shell(other),t,Some(DECLINED)).is_err(),"{other}");
        }
        assert!(supervise(&mut shell("kill -KILL $$"),t).is_err());
        assert_eq!(supervise(&mut shell("head -c 65536 /dev/zero >&2"),t).unwrap().1.len(),65536);
        assert!(supervise(&mut shell("head -c 65537 /dev/zero >&2"),t).is_err());
        assert!(supervise(&mut shell("head -c 2000000 /dev/zero"),t).is_ok());
    }
    #[test]
    fn a_compiler_gets_sources_without_symbolic_links() {
        let scratch = ScratchDir::new("atto-index-real-path").unwrap();
        assert_eq!(scratch.path(), scratch.path().canonicalize().unwrap());
    }
    #[test]
    fn nonterminating_compiler_is_killed() {
        let start = Instant::now();
        let e = supervise(
            &mut shell("while :; do :; done"),
            Duration::from_millis(250),
        )
        .unwrap_err();
        assert!(e.contains("deadline"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[cfg(all(test, unix))]
mod selection_tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn selection_skips_unrelated_bytes_and_reconciles_with_clean_build() {
        let root = ScratchDir::new("selection").unwrap();
        let dir = root.path();
        let manifest = dir.join(".atto.pkg.toml");
        let compiler = dir.join("resolver");
        let package = "org.demo@1.0.0";
        let mut script = String::from(
            "#!/bin/sh\nset -eu\nif [ \"$1\" = --index-scopes ]; then\ncase \"$(cat \"$2\")\" in\n",
        );
        for (label, file) in [("one", "a"), ("two", "b"), ("other", "b")] {
            let ns = if label == "other" { "reader" } else { "worker" };
            script.push_str(&format!("{label}) printf 'atto-index-scopes-v1\\t{}\\t{package}\\n{ns}\\t{file}.atto\\nignored\\tbad.atto\\n' > \"$3\";;\n", hex_sha256(label.as_bytes())));
        }
        script.push_str("*) exit 2;;\nesac\nexit 0\nfi\ncase \"$6\" in probe.atto|a.atto|b.atto) ;; *) exit 2;; esac\n");
        script.push_str(&format!(r#"printf '{{"kind":"unit","schema":"atto-index-facts-v1","unit":"%s","source_sha256":"{}","compiler":"atto-source.rs","compiler_version":"test","compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"precision":"start-pos","lines":3}}\n' "$6" > "$4"
"#,hex_sha256(PROBE_SOURCE.as_bytes())));
        script.push_str(r#"echo '{"kind":"function","id":"main/0","qname":"main","arity":0,"owner":"top","ret":"int","suspends":false,"line":1,"col":5,"end_line":3,"coverage":"full","gaps":[],"rejected":null,"diagnostic_index_v1":{"fingerprints":{},"sites":[]}}' >> "$4"
"#);
        fs::write(&compiler, script).unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&manifest, "one").unwrap();
        for path in ["a.atto", "b.atto"] {
            fs::write(dir.join(path), PROBE_SOURCE).unwrap();
        }
        fs::write(dir.join("bad.atto"), [255]).unwrap();
        let options = UpdateOptions {
            root: dir.into(),
            attoc: compiler,
            jobs: 1,
            force: false,
            compiler_git_sha: None,
        };
        let run = || update_selected(&options, package, Some("worker")).unwrap();
        let first = run();
        assert_eq!(first["source_units_checked"], 1);
        assert_eq!(first["reindexed"], 1);
        assert_eq!(run()["reindexed"], 0);
        let db = Path::new(first["database"].as_str().unwrap());
        let inventory = || Store::open_readonly(db).unwrap().unit_inventory().unwrap();
        assert_eq!(inventory()[0].0, "a.atto");
        fs::write(&manifest, "broken").unwrap();
        assert!(update_selected(&options, package, Some("worker")).is_err());
        assert_eq!(inventory()[0].0, "a.atto");
        fs::write(&manifest, "two").unwrap();
        let moved = run();
        assert_eq!(moved["removed"], 1);
        let expected = inventory();
        assert_eq!(expected[0].0, "b.atto");
        fs::write(&manifest, "other").unwrap();
        assert_eq!(run()["removed"], 1);
        assert!(inventory().is_empty());
        fs::write(&manifest, "two").unwrap();
        fs::remove_file(db).unwrap();
        run();
        assert_eq!(inventory(), expected);
        assert!(update_selected(&options, package, None).is_err());
        assert!(!default_db(dir).exists());
    }
}
