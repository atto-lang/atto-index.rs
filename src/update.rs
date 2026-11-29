//! Incremental workspace refresh: `atto-index update <root>`.
//!
//! 1. Walk `<root>` for `*.atto` (skipping `.git`, `target`, `node_modules`,
//!    `.atto`).
//! 2. Stat fast path: unchanged size + mtime + compiler version means the
//!    unit is fresh, so it is not even hashed.
//! 3. Otherwise hash; an identical SHA-256 only refreshes the stat record.
//! 4. Changed units are compiled by `attoc --check <file> --index <facts>`
//!    in parallel (`--jobs`), then replaced one transaction each.
//! 5. Units whose file disappeared are deleted (cascade).
//!
//! Nothing outside the changed units is rewritten.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::Store;
use crate::{err, Result};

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
                let rel = path
                    .strip_prefix(root)
                    .map_err(err)?
                    .to_string_lossy()
                    .replace('\\', "/");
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
    Ok(out)
}

/// Version string reported by the facts the given attoc writes, probed once.
fn attoc_version(attoc: &Path, scratch: &Path) -> Result<String> {
    let probe = scratch.join("probe.atto");
    std::fs::write(&probe, "fnc main(): int {\n  return 0;\n}\n").map_err(err)?;
    let out = scratch.join("probe.jsonl");
    let status = Command::new(attoc)
        .arg("--check")
        .arg(&probe)
        .arg("--index")
        .arg(&out)
        .output()
        .map_err(|e| {
            format!(
                "cannot run attoc '{}': {e} (set --attoc or ATTOC)",
                attoc.display()
            )
        })?;
    if !out.exists() {
        return Err(format!(
            "attoc '{}' does not support --index: {}",
            attoc.display(),
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    let text = std::fs::read_to_string(&out).map_err(err)?;
    let unit = crate::facts::parse(&text)?;
    Ok(unit.compiler_version)
}

pub fn update(store: &mut Store, opts: &UpdateOptions) -> Result<Value> {
    let t0 = Instant::now();
    let root = opts
        .root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", opts.root.display()))?;
    let scratch = std::env::temp_dir().join(format!(
        "atto-index-{}-{}",
        std::process::id(),
        t0.elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&scratch).map_err(err)?;
    let result = update_inner(store, opts, &root, &scratch, t0);
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn update_inner(
    store: &mut Store,
    opts: &UpdateOptions,
    root: &Path,
    scratch: &Path,
    t0: Instant,
) -> Result<Value> {
    let version = attoc_version(&opts.attoc, scratch)?;
    let files = scan(root)?;
    let known: std::collections::BTreeMap<String, (String, i64, i64, String)> = store
        .unit_inventory()?
        .into_iter()
        .map(|(p, s, z, m, v)| (p, (s, z, m, v)))
        .collect();
    let mut todo: Vec<(&FileStat, Vec<u8>, String)> = Vec::new();
    let (mut unchanged, mut touched) = (0usize, 0usize);
    for f in &files {
        let prior = known.get(&f.rel);
        if !opts.force {
            if let Some((_, size, mtime, v)) = prior {
                if *size == f.size && *mtime == f.mtime_ns && *v == version {
                    unchanged += 1;
                    continue;
                }
            }
        }
        let bytes = std::fs::read(&f.abs).map_err(|e| format!("{}: {e}", f.abs.display()))?;
        let sha = hex_sha256(&bytes);
        if !opts.force {
            if let Some((psha, _, _, v)) = prior {
                if *psha == sha && *v == version {
                    store.touch_unit(&f.rel, f.size, f.mtime_ns)?;
                    touched += 1;
                    continue;
                }
            }
        }
        todo.push((f, bytes, sha));
    }
    // Compile changed units in parallel; ingest serially (one writer).
    let jobs = opts.jobs.max(1);
    let results: Vec<std::result::Result<PathBuf, String>> = {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<Option<std::result::Result<PathBuf, String>>>> =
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
                    let mut cmd = Command::new(&opts.attoc);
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
                    let r = match cmd.output() {
                        Ok(o) if out.exists() => {
                            let _ = o;
                            Ok(out)
                        }
                        Ok(o) => Err(format!(
                            "{}: attoc wrote no facts (exit {:?}): {}",
                            f.rel,
                            o.status.code(),
                            String::from_utf8_lossy(&o.stderr).trim()
                        )),
                        Err(e) => Err(format!("{}: cannot run attoc: {e}", f.rel)),
                    };
                    *slots[i].lock().unwrap() = Some(r);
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
    let mut reindexed = Vec::new();
    let mut failed = Vec::new();
    let mut rows = 0usize;
    for ((f, bytes, sha), r) in todo.iter().zip(results) {
        match r.and_then(|facts| {
            let text = std::fs::read_to_string(&facts).map_err(err)?;
            let unit = crate::facts::parse(&text)?;
            if unit.sha256 != *sha {
                return Err(format!("{}: file changed while indexing (retry)", f.rel));
            }
            let src = String::from_utf8_lossy(bytes);
            crate::ingest::replace_unit(store, &unit, Some(&src), f.size, f.mtime_ns)
        }) {
            Ok(s) => {
                rows += s.rows;
                reindexed.push(json!({"unit": f.rel}));
            }
            Err(e) => failed.push(json!({"unit": f.rel, "error": e})),
        }
    }
    let on_disk: std::collections::BTreeSet<&str> = files.iter().map(|f| f.rel.as_str()).collect();
    let gone: Vec<String> = known
        .keys()
        .filter(|p| !on_disk.contains(p.as_str()))
        .cloned()
        .collect();
    let removed = store.remove_units(&gone)?;
    Ok(json!({
        "root": root.display().to_string(),
        "compiler_version": version,
        "scanned": files.len(),
        "unchanged": unchanged + touched,
        "reindexed": reindexed.len(),
        "rows_written": rows,
        "removed": removed,
        "failed": failed,
        "units_reindexed": reindexed,
        "generation": store.generation()?,
        "elapsed_ms": t0.elapsed().as_millis() as u64,
    }))
}

/// Units whose on-disk content no longer matches the index (stat check,
/// then hash), plus missing and unindexed files.
pub fn staleness(store: &Store, root: &Path) -> Result<Value> {
    let files = scan(root)?;
    let known: std::collections::BTreeMap<String, (String, i64, i64, String)> = store
        .unit_inventory()?
        .into_iter()
        .map(|(p, s, z, m, v)| (p, (s, z, m, v)))
        .collect();
    let mut stale = Vec::new();
    let mut unindexed = Vec::new();
    for f in &files {
        match known.get(&f.rel) {
            None => unindexed.push(f.rel.clone()),
            Some((sha, size, mtime, _)) => {
                if *size == f.size && *mtime == f.mtime_ns {
                    continue;
                }
                let bytes = std::fs::read(&f.abs).map_err(err)?;
                if hex_sha256(&bytes) != *sha {
                    stale.push(f.rel.clone());
                }
            }
        }
    }
    let on_disk: std::collections::BTreeSet<&str> = files.iter().map(|f| f.rel.as_str()).collect();
    let missing: Vec<&String> = known
        .keys()
        .filter(|p| !on_disk.contains(p.as_str()))
        .collect();
    Ok(
        json!({"fresh": stale.is_empty() && unindexed.is_empty() && missing.is_empty(),
        "stale": stale, "unindexed": unindexed, "missing": missing}),
    )
}
