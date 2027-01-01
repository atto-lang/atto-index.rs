//! `atto-index-facts-v1` reader. Fail closed: an unknown schema, an unknown
//! record kind, a missing field or a reference to an undeclared function makes
//! the whole unit invalid, so a malformed producer can never half-update the
//! index. Normative description: `docs/FACTS_V1.md`.

use serde_json::Value;

use crate::Result;

pub const SCHEMA: &str = "atto-index-facts-v1";

#[derive(Debug, Clone)]
pub struct Unit {
    pub path: String,
    pub sha256: String,
    pub compiler: String,
    pub compiler_version: String,
    pub compiler_git_sha: Option<String>,
    pub outcome: String,
    pub diagnostic: Option<Value>,
    pub lines: i64,
    /// Other source files the compiler read to check this one, by unit path.
    pub dependencies: Vec<Dependency>,
    /// Every non-header record, in file order.
    pub records: Vec<Value>,
}

/// One file a unit imports, directly or through another file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub unit: String,
    /// Hash of the content the compiler read; `None` when it could not read it.
    pub sha256: Option<String>,
}

const KINDS: &[&str] = &[
    "function",
    "binding",
    "guard",
    "ref",
    "field_ref",
    "call",
    "flow",
    "site",
];

fn s<'a>(v: &'a Value, k: &str, line: usize) -> Result<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("facts line {line}: missing string field '{k}'"))
}

/// Canonical, portable workspace-relative identity; no delimiter aliasing,
/// traversal or lossy UTF-8 normalization. Does not resolve filesystem symlinks.
pub fn validate_unit_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.contains(':')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err("invalid canonical workspace-relative unit path".into());
    }
    Ok(())
}
fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn validate_source_identity(unit: &Unit) -> Result<()> {
    validate_unit_path(&unit.path)?;
    if !valid_sha256(&unit.sha256) {
        return Err("invalid source SHA-256".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for d in &unit.dependencies {
        validate_unit_path(&d.unit)?;
        if d.unit == unit.path || !seen.insert(&d.unit) {
            return Err(format!("invalid or repeated dependency '{}'", d.unit));
        }
        if d.sha256.as_deref().is_some_and(|s| !valid_sha256(s)) {
            return Err("invalid dependency SHA-256".into());
        }
    }
    Ok(())
}
fn dependencies(h: &Value) -> Result<Vec<Dependency>> {
    let Some(list) = h.get("dependencies") else {
        return Ok(Vec::new());
    };
    list.as_array()
        .ok_or("facts line 1: 'dependencies' must be an array")?
        .iter()
        .map(|d| {
            Ok(Dependency {
                unit: s(d, "unit", 1)?.to_string(),
                sha256: match d.get("sha256") {
                    Some(Value::Null) => None,
                    _ => Some(s(d, "sha256", 1)?.to_string()),
                },
            })
        })
        .collect()
}
// Zero is valid for position-free producers. Optional coordinates may be
// absent, but a supplied coordinate must be a nonnegative signed integer.
fn validate_position(v: &Value, key: &str, line: usize, required: bool) -> Result<()> {
    match v.get(key) {
        None if !required => Ok(()),
        Some(value) if value.as_i64().is_some_and(|n| n >= 0) => Ok(()),
        _ => Err(format!(
            "facts line {line}: invalid nonnegative integer field '{key}'"
        )),
    }
}

/// These facts are authoritative compiler metadata, not consumer defaults.
pub(crate) fn validate_semantic_fields(record: &Value) -> Result<()> {
    let (string_field, bool_field) = match record.get("kind").and_then(Value::as_str) {
        Some("function") => ("ret", "suspends"),
        Some("binding") => ("type", "mutable"),
        _ => return Ok(()),
    };
    if !record
        .get(string_field)
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(format!(
            "missing or invalid compiler semantic field '{string_field}'"
        ));
    }
    if !record.get(bool_field).is_some_and(Value::is_boolean) {
        return Err(format!(
            "missing or invalid compiler semantic field '{bool_field}'"
        ));
    }
    Ok(())
}

pub fn parse(text: &str) -> Result<Unit> {
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty());
    let (_, first) = lines.next().ok_or("facts: empty input")?;
    let h: Value = crate::strict_json::parse(first).map_err(|e| format!("facts line 1: {e}"))?;
    if h.get("kind").and_then(Value::as_str) != Some("unit") {
        return Err("facts line 1: first record must be kind=unit".into());
    }
    let schema = s(&h, "schema", 1)?;
    if schema != SCHEMA {
        return Err(format!(
            "facts: unsupported schema '{schema}' (expected {SCHEMA})"
        ));
    }
    validate_position(&h, "lines", 1, false)?;
    let mut unit = Unit {
        path: s(&h, "unit", 1)?.to_string(),
        sha256: s(&h, "source_sha256", 1)?.to_string(),
        compiler: s(&h, "compiler", 1)?.to_string(),
        compiler_version: s(&h, "compiler_version", 1)?.to_string(),
        compiler_git_sha: h
            .get("compiler_git_sha")
            .and_then(Value::as_str)
            .map(str::to_string),
        outcome: s(&h, "outcome", 1)?.to_string(),
        diagnostic: h.get("diagnostic").filter(|d| !d.is_null()).cloned(),
        lines: h.get("lines").and_then(Value::as_i64).unwrap_or(0),
        dependencies: dependencies(&h)?,
        records: Vec::new(),
    };
    validate_source_identity(&unit)?;
    if !matches!(unit.outcome.as_str(), "accepted" | "rejected") {
        return Err(format!("facts: invalid outcome '{}'", unit.outcome));
    }
    let mut fns = std::collections::BTreeSet::new();
    let mut sites = std::collections::BTreeSet::new();
    for (i, l) in lines {
        let n = i + 1;
        let v: Value = crate::strict_json::parse(l).map_err(|e| format!("facts line {n}: {e}"))?;
        let kind = s(&v, "kind", n)?;
        if !KINDS.contains(&kind) {
            return Err(format!("facts line {n}: unknown record kind '{kind}'"));
        }
        validate_semantic_fields(&v).map_err(|e| format!("facts line {n}: {e}"))?;
        if kind == "function" {
            if !fns.insert(s(&v, "id", n)?.to_string()) {
                return Err(format!("facts line {n}: duplicate function identity"));
            }
        } else {
            let f = s(&v, "fn", n)?;
            if !fns.contains(f) {
                return Err(format!(
                    "facts line {n}: record refers to undeclared function '{f}'"
                ));
            }
        }
        validate_position(&v, "line", n, true)?;
        validate_position(&v, "col", n, false)?;
        if kind == "function" {
            validate_position(&v, "end_line", n, false)?;
        }
        if kind == "site" {
            if let Some(id) = v.get("id") {
                let key = id.as_str().ok_or("site id must be a string")?;
                let owner = s(&v, "fn", n)?;
                let prefix = format!("{owner}/site/");
                let ordinal = key
                    .strip_prefix(&prefix)
                    .ok_or("site key must belong to its function")?;
                let parsed = ordinal.parse::<u64>().map_err(|_| "invalid site ordinal")?;
                if ordinal != parsed.to_string()
                    || key.contains("::")
                    || key.starts_with("builtin:")
                    || key.len() > 512
                    || !sites.insert(key.to_owned())
                {
                    return Err("invalid or duplicate site key".into());
                }
            }
        }
        unit.records.push(v);
    }
    Ok(unit)
}
