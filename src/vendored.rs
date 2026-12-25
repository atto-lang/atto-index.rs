//! Vendored shared-stdlib provenance: `atto-index vendored [ROOT]`.
//!
//! atto-source.* backends pin copies of `atto-common-source/stdlib` and record
//! them in `vendor/atto-stdlib/lock.json` (version 1). Each unit names the
//! canonical source path, the pinned upstream commit, `source_sha256` (the
//! canonical bytes) and `output_sha256` (the backend's file as built; equal to
//! `source_sha256` for a whole-file pin, different when an extension or
//! variant applies).
//!
//! This report joins the lock with the files on disk and with the index, so
//! an agent can tell that `library/core/cmp.atto` is a copy of
//! `atto-common-source:stdlib/core/cmp.atto@<commit>`, and whether the copy
//! has drifted from its pin. Nothing is written; the lock is read on demand.

use std::path::{Component, Path};

use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::store::Store;
use crate::update::hex_sha256;
use crate::{err, Result};

pub const LOCK_PATH: &str = "vendor/atto-stdlib/lock.json";
const UPSTREAM_REPO: &str = "atto-lang/atto-common-source";
const LOCK_LIMIT: u64 = 4 * 1024 * 1024;
const FILE_LIMIT: u64 = 16 * 1024 * 1024;
/// Unit keys this reader understands. Others are reported per unit, not refused,
/// so a newer lock producer does not break older indexes.
const KNOWN_KEYS: &[&str] = &[
    "source", "output", "source_sha256", "output_sha256",
    "extension", "extension_sha256", "variant_reason", "module_wrap",
];

/// A workspace-relative path with no root, prefix or `..` component.
fn safe_rel(p: &str) -> bool {
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn read_limited(path: &Path, limit: u64) -> std::result::Result<Option<Vec<u8>>, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(m) if !m.is_file() => Err(format!("{}: not a regular file", path.display())),
        Ok(m) if m.len() > limit => Err(format!("{}: larger than {limit} bytes", path.display())),
        Ok(_) => std::fs::read(path).map(Some).map_err(|e| format!("{}: {e}", path.display())),
    }
}

/// Validate a parsed lock and return its units, or the reasons it is unusable.
pub fn parse_lock(lock: &Value) -> std::result::Result<Vec<Value>, Vec<String>> {
    let mut errors = Vec::new();
    if lock["version"] != 1 {
        errors.push("lock version must be 1".to_string());
    }
    let units = lock["units"].as_array().cloned().unwrap_or_default();
    if lock["units"].as_array().is_none() {
        errors.push("lock units must be an array".into());
    }
    let mut outputs = std::collections::BTreeSet::new();
    for (i, u) in units.iter().enumerate() {
        for k in ["source", "output"] {
            match u[k].as_str() {
                Some(p) if safe_rel(p) => {}
                _ => errors.push(format!("units[{i}].{k} must be a workspace-relative path")),
            }
        }
        for k in ["source_sha256", "output_sha256"] {
            if !u[k].as_str().is_some_and(is_sha) {
                errors.push(format!("units[{i}].{k} must be lowercase sha256 hex"));
            }
        }
        if let Some(e) = u.get("extension") {
            if !e.as_str().is_some_and(safe_rel) || !u["extension_sha256"].as_str().is_some_and(is_sha) {
                errors.push(format!("units[{i}]: extension needs a relative path and extension_sha256"));
            }
        }
        match (u.get("extension"), u.get("variant_reason")) {
            (Some(_), Some(_)) => errors.push(format!("units[{i}]: extension and variant_reason are mutually exclusive")),
            (None, Some(v)) if !v.as_str().is_some_and(|s| !s.trim().is_empty()) => {
                errors.push(format!("units[{i}].variant_reason must be a nonempty string"))
            }
            _ => {}
        }
        // module_wrap: sync wraps the whole shared source in a named module, so
        // output_sha256 covers the wrapped bytes. It must be `true` and cannot
        // be combined with an extension or a variant (docs/SHARED_STDLIB.md).
        if let Some(m) = u.get("module_wrap") {
            if m != &Value::Bool(true) {
                errors.push(format!("units[{i}].module_wrap must be true when present"));
            } else if u.get("extension").is_some() || u.get("variant_reason").is_some() {
                errors.push(format!("units[{i}]: module_wrap is mutually exclusive with extension and variant_reason"));
            }
        }
        if let Some(o) = u["output"].as_str() {
            if !outputs.insert(o.to_string()) {
                errors.push(format!("units[{i}].output '{o}' is listed twice"));
            }
        }
    }
    if errors.is_empty() { Ok(units) } else { Err(errors) }
}

/// Provenance report for `root`. `present: false` when there is no lock.
pub fn report(store: &Store, root: &Path) -> Result<Value> {
    let lock_abs = root.join(LOCK_PATH);
    let Some(bytes) = read_limited(&lock_abs, LOCK_LIMIT)? else {
        return Ok(json!({"present": false, "lock": LOCK_PATH}));
    };
    let lock: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{LOCK_PATH}: {e}"))?;
    let units = match parse_lock(&lock) {
        Ok(u) => u,
        Err(errors) => return Ok(json!({"present": true, "lock": LOCK_PATH, "valid": false, "errors": errors})),
    };
    let commit = lock["upstream"]["commit"].as_str().unwrap_or("");
    let mut indexed = store.conn.prepare("SELECT sha256 FROM units WHERE path=?1").map_err(err)?;
    let (mut drifted, mut missing, mut stale_index) = (0usize, 0usize, 0usize);
    let mut rows = Vec::with_capacity(units.len());
    for u in &units {
        let (source, output) = (u["source"].as_str().unwrap(), u["output"].as_str().unwrap());
        let (src_sha, out_sha) = (u["source_sha256"].as_str().unwrap(), u["output_sha256"].as_str().unwrap());
        let disk = read_limited(&root.join(output), FILE_LIMIT)?.map(|b| hex_sha256(&b));
        let index_sha: Option<String> = indexed.query_row([output], |r| r.get(0)).optional().map_err(err)?;
        let variant = u.get("variant_reason").and_then(Value::as_str);
        let kind = if variant.is_some() {
            "variant"
        } else if u.get("extension").is_some() {
            "extension"
        } else if u.get("module_wrap").is_some() {
            "module_wrap"
        } else if src_sha == out_sha {
            "whole_file"
        } else {
            "transformed"
        };
        // DRIFTED: the bytes on disk differ from the backend's own declared
        // output. A declared variant whose bytes match is VARIANT, never DRIFTED.
        let state = match disk.as_deref() {
            None => { missing += 1; "MISSING" }
            Some(d) if d == out_sha && variant.is_some() => "VARIANT",
            Some(d) if d == out_sha => "PINNED",
            Some(_) => { drifted += 1; "DRIFTED" }
        };
        let index = match (index_sha.as_deref(), disk.as_deref()) {
            (None, _) => "UNINDEXED",
            (Some(i), Some(d)) if i == d => "CURRENT",
            _ => { stale_index += 1; "STALE" }
        };
        let mut row = json!({
            "output": output,
            "canonical": {"repo": UPSTREAM_REPO, "commit": commit, "path": source, "sha256": src_sha},
            "kind": kind,
            "whole_file_pin": kind == "whole_file",
            "output_sha256": out_sha,
            "disk_sha256": disk,
            "state": state,
            "index": index,
        });
        if let Some(e) = u.get("extension") {
            row["extension"] = json!({"path": e, "sha256": u["extension_sha256"]});
        }
        if let Some(v) = variant {
            row["variant_reason"] = json!(v);
        }
        if let Some(m) = u.get("module_wrap") {
            row["module_wrap"] = m.clone();
        }
        let extra: Vec<&String> = u
            .as_object()
            .map(|o| o.keys().filter(|k| !KNOWN_KEYS.contains(&k.as_str())).collect())
            .unwrap_or_default();
        if !extra.is_empty() {
            row["unknown_keys"] = json!(extra);
        }
        rows.push(row);
    }
    Ok(json!({
        "present": true,
        "lock": LOCK_PATH,
        "valid": true,
        "upstream": {"repo": UPSTREAM_REPO, "commit": commit, "tree": lock["upstream"]["tree"]},
        "summary": {"units": rows.len(), "drifted": drifted, "missing": missing, "stale_index": stale_index},
        "note": "PINNED/VARIANT compare disk bytes with output_sha256 only; they do not re-derive the output from the canonical source plus extension.",
        "units": rows,
    }))
}

/// Canonical upstream identity for one workspace path, if the lock pins it.
pub fn canonical_of(root: &Path, path: &str) -> Result<Option<Value>> {
    let Some(bytes) = read_limited(&root.join(LOCK_PATH), LOCK_LIMIT)? else { return Ok(None) };
    let lock: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{LOCK_PATH}: {e}"))?;
    let Ok(units) = parse_lock(&lock) else { return Ok(None) };
    Ok(units.iter().find(|u| u["output"] == path).map(|u| json!({
        "repo": UPSTREAM_REPO,
        "commit": lock["upstream"]["commit"],
        "path": u["source"],
        "sha256": u["source_sha256"],
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(c: char) -> String { std::iter::repeat_n(c, 64).collect() }

    #[test]
    fn lock_rejects_escaping_paths_bad_hashes_and_duplicates() {
        let good = json!({"version":1,"units":[{"source":"stdlib/core/cmp.atto","output":"library/core/cmp.atto","source_sha256":sha('a'),"output_sha256":sha('a')}]});
        assert_eq!(parse_lock(&good).unwrap().len(), 1);
        for bad in [
            json!({"version":2,"units":[]}),
            json!({"version":1,"units":[{"source":"../x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('a')}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"/etc/x","source_sha256":sha('a'),"output_sha256":sha('a')}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('A'),"output_sha256":sha('a')}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('a'),"extension":"e.inc"}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('b'),"extension":"e.inc","extension_sha256":sha('e'),"variant_reason":"both"}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('b'),"variant_reason":" "}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('a'),"module_wrap":"yes"}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('a'),"module_wrap":false}]}),
            json!({"version":1,"units":[{"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('b'),"module_wrap":true,"variant_reason":"v"}]}),
            json!({"version":1,"units":[
                {"source":"x.atto","output":"x.atto","source_sha256":sha('a'),"output_sha256":sha('a')},
                {"source":"y.atto","output":"x.atto","source_sha256":sha('b'),"output_sha256":sha('b')}]}),
        ] {
            assert!(parse_lock(&bad).is_err(), "{bad}");
        }
    }
}
