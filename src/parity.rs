//! Cross-compiler fact parity (`atto-index parity A.jsonl B.jsonl`).
//!
//! Two producers (e.g. atto-source.rs and atto-source.java) indexing the same
//! source must agree on the *position-free* facts: function keys and
//! signatures, binding keys (`name@n` by declaration order), types, roles,
//! parameter indexes, call targets and kinds, argument reads, lineage edges,
//! guard structure (form, arm, parent, reads, negated siblings), and the
//! multiset of refs and statement sites. Positions, condition text and
//! producer identity are dropped, because producers differ in span
//! precision. The source hash and outcome are kept, so the producers must
//! have indexed the same bytes.
//!
//! The comparison is a multiset diff of canonical JSON records.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::Result;

const DROP: &[&str] = &[
    "line",
    "col",
    "end_line",
    "text",
    "compiler",
    "compiler_version",
    "compiler_git_sha",
    "precision",
    "lines",
    "diagnostic",
];

pub(crate) fn canonical(v: &Value) -> String {
    let mut v = v.clone();
    if let Some(m) = v.as_object_mut() {
        for k in DROP {
            m.remove(*k);
        }
        // rejected diagnostics differ in wording across compilers; keep only whether rejected
        if let Some(r) = m.get_mut("rejected") {
            if !r.is_null() {
                *r = json!(true);
            }
        }
    }
    v.to_string() // serde_json maps are sorted: canonical key order
}

fn multiset(unit: &crate::facts::Unit) -> Result<BTreeMap<String, i64>> {
    let mut m = BTreeMap::new();
    let header = json!({"kind": "unit", "unit": unit.path, "source_sha256": unit.sha256, "outcome": unit.outcome});
    *m.entry(canonical(&header)).or_insert(0) += 1;
    for r in &unit.records {
        *m.entry(canonical(r)).or_insert(0) += 1;
    }
    Ok(m)
}

pub fn compare(left: &str, right: &str) -> Result<Value> {
    let left = crate::facts::parse(left)?;
    let right = crate::facts::parse(right)?;
    let declared_full = |u: &crate::facts::Unit| {
        let functions: Vec<_> = u
            .records
            .iter()
            .filter(|r| r["kind"] == "function")
            .collect();
        u.outcome == "accepted"
            && u.diagnostic.is_none()
            && !functions.is_empty()
            && functions.iter().all(|r| {
                r["coverage"] == "full"
                    && r["gaps"].as_array().is_some_and(Vec::is_empty)
                    && r.get("rejected").is_some_and(Value::is_null)
            })
    };
    let valid_name =
        |name: &str| !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || c.is_control());
    let distinct_producer_labels = valid_name(&left.compiler)
        && valid_name(&right.compiler)
        && left.compiler != right.compiler;
    let producer_versions_present =
        !left.compiler_version.trim().is_empty() && !right.compiler_version.trim().is_empty();
    let matching_source_claim = left.path == right.path
        && left.sha256 == right.sha256
        && left.sha256.len() == 64
        && left
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let full_declared_profile = declared_full(&left) && declared_full(&right);
    let (a, b) = (multiset(&left)?, multiset(&right)?);
    let mut only_left = Vec::new();
    let mut only_right = Vec::new();
    let mut by_kind: BTreeMap<String, (i64, i64, i64)> = BTreeMap::new(); // (left, right, matched)
    let kind = |k: &str| {
        serde_json::from_str::<Value>(k)
            .ok()
            .and_then(|v| v["kind"].as_str().map(str::to_string))
            .unwrap_or_default()
    };
    for (k, n) in &a {
        let m = *b.get(k).unwrap_or(&0);
        let e = by_kind.entry(kind(k)).or_default();
        e.0 += n;
        e.2 += (*n).min(m);
        for _ in 0..(n - m).max(0) {
            only_left.push(serde_json::from_str::<Value>(k).unwrap_or(Value::Null));
        }
    }
    for (k, n) in &b {
        let m = *a.get(k).unwrap_or(&0);
        by_kind.entry(kind(k)).or_default().1 += n;
        for _ in 0..(n - m).max(0) {
            only_right.push(serde_json::from_str::<Value>(k).unwrap_or(Value::Null));
        }
    }
    let equal = only_left.is_empty() && only_right.is_empty();
    Ok(json!({
        "equal": equal,
        "distinct_producer_labels": distinct_producer_labels,
        "matching_source_claim": matching_source_claim,
        "producer_versions_present": producer_versions_present,
        "full_declared_profile": full_declared_profile,
        "parity_candidate": equal && distinct_producer_labels && producer_versions_present && matching_source_claim && full_declared_profile,
        "parity_certified": false,
        "by_kind": by_kind.iter().map(|(k, (l, r, m))| json!({"kind": k, "left": l, "right": r, "matched": m})).collect::<Vec<_>>(),
        "only_left": only_left, "only_right": only_right,
        "scope": "position-free facts; spans, condition text and producer identity are not compared",
    }))
}

#[derive(Debug, PartialEq, Eq)]
struct Declaration {
    qname: String,
    ret: String,
    parameters: BTreeMap<u64, (String, String)>,
    arity: u64,
}

fn required_string<'a>(v: &'a Value, field: &str) -> Result<&'a str> {
    v.get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing declaration field {field}"))
}

fn declarations(unit: &crate::facts::Unit) -> Result<BTreeMap<String, Declaration>> {
    if unit.outcome != "accepted" || unit.diagnostic.is_some() {
        return Err("declaration parity requires accepted units".into());
    }
    let mut out = BTreeMap::new();
    for record in &unit.records {
        if record["kind"] != "function" {
            continue;
        }
        let id = required_string(record, "id")?;
        let qname = required_string(record, "qname")?;
        let arity = record["arity"]
            .as_u64()
            .filter(|n| *n <= 1024)
            .ok_or("invalid declaration arity")?;
        let ret = required_string(record, "ret")?;
        if record["owner"] != "top"
            || record["suspends"] != false
            || !matches!(ret, "int" | "bool" | "void")
            || id != format!("{qname}/{arity}")
            || qname.contains("::")
            || qname.contains('#')
            || qname.contains('/')
            || !record.get("rejected").is_some_and(Value::is_null)
        {
            return Err(format!("unsupported declaration {id}"));
        }
        if out
            .insert(
                id.to_owned(),
                Declaration {
                    qname: qname.to_owned(),
                    ret: ret.to_owned(),
                    arity,
                    parameters: BTreeMap::new(),
                },
            )
            .is_some()
        {
            return Err(format!("duplicate declaration {id}"));
        }
    }
    if out.is_empty() {
        return Err("empty declaration inventory".into());
    }
    for record in &unit.records {
        if record["kind"] != "binding" || record["role"] != "param" {
            continue;
        }
        let f = required_string(record, "fn")?;
        let declaration = out.get_mut(f).ok_or("parameter owner is missing")?;
        let name = required_string(record, "name")?;
        let ty = required_string(record, "type")?;
        let idx = record["param_index"]
            .as_u64()
            .filter(|n| *n < declaration.arity)
            .ok_or("parameter index outside arity")?;
        if record["mutable"] != false
            || !matches!(ty, "int" | "bool")
            || required_string(record, "id")? != format!("{f}#{name}@0")
            || declaration
                .parameters
                .values()
                .any(|(prior, _)| prior == name)
        {
            return Err(format!("unsupported or duplicate parameter for {f}"));
        }
        if declaration
            .parameters
            .insert(idx, (name.into(), ty.into()))
            .is_some()
        {
            return Err(format!("duplicate parameter index for {f}"));
        }
    }
    for (id, declaration) in &out {
        if declaration.parameters.len() as u64 != declaration.arity {
            return Err(format!("incomplete parameter inventory for {id}"));
        }
    }
    Ok(out)
}

/// Compare only the closed scalar declaration/ordered parameter projection.
/// Source bytes are mandatory and independently hashed. Equality is explicitly
/// not body, ownership, effect, runtime, or full fact parity.
pub fn compare_declarations(source: &[u8], left: &str, right: &str) -> Result<Value> {
    let l = crate::facts::parse(left)?;
    let r = crate::facts::parse(right)?;
    let digest = crate::update::hex_sha256(source);
    if l.sha256 != digest || r.sha256 != digest || l.path != r.path {
        return Err("declaration parity source digest or unit identity mismatch".into());
    }
    let producer = |name: &str| {
        name.strip_prefix("atto-source.").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    };
    if l.compiler == r.compiler
        || !producer(&l.compiler)
        || !producer(&r.compiler)
        || l.compiler_version.trim().is_empty()
        || r.compiler_version.trim().is_empty()
    {
        return Err("declaration parity requires distinct canonical declared compiler identities and versions".into());
    }
    let a = declarations(&l)?;
    let b = declarations(&r)?;
    let differences: Vec<_> = a
        .keys()
        .chain(b.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|id| a.get(*id) != b.get(*id))
        .cloned()
        .collect();
    Ok(json!({
        "equal": differences.is_empty(),
        "scope": "closed-scalar-declarations-v1",
        "full_fact_parity": false,
        "source_sha256": digest,
        "unit": l.path,
        "left_compiler": l.compiler,
        "right_compiler": r.compiler,
        "left_functions": a.len(),
        "right_functions": b.len(),
        "differing_functions": differences,
        "not_compared": ["function bodies", "source spans", "control flow", "lineage",
            "ownership", "effects", "runtime behavior", "guest artifacts"],
    }))
}

/// Evidence admission for the *declared position-free profile*, not compiler
/// attestation. The caller supplies independently acquired exact source bytes.
/// A match between two rejected, empty, partial, or same-producer streams is
/// useful for diagnosis but cannot count as accepted cross-backend parity.
pub fn compare_source_bound(left: &str, right: &str, source: &[u8]) -> Result<Value> {
    let l = crate::facts::parse(left)?;
    let r = crate::facts::parse(right)?;
    let hash = crate::update::hex_sha256(source);
    let mut report = compare(left, right)?;
    let mut blockers = Vec::new();
    if l.sha256 != hash || r.sha256 != hash {
        blockers.push("source_digest_mismatch");
    }
    // Names are opaque declared producer identities, but whitespace/control
    // aliases must not manufacture a second producer from the same name.
    let valid_name =
        |name: &str| !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || c.is_control());
    if !valid_name(&l.compiler) || !valid_name(&r.compiler) || l.compiler == r.compiler {
        blockers.push("distinct_producers_required");
    }
    if l.compiler_version.trim().is_empty() || r.compiler_version.trim().is_empty() {
        blockers.push("producer_version_required");
    }
    for (unit, label) in [(&l, "left"), (&r, "right")] {
        if unit.outcome != "accepted" || unit.diagnostic.is_some() {
            blockers.push(if label == "left" {
                "left_not_accepted"
            } else {
                "right_not_accepted"
            });
        }
        let functions: Vec<_> = unit
            .records
            .iter()
            .filter(|v| v["kind"] == "function")
            .collect();
        if functions.is_empty()
            || functions.iter().any(|f| {
                f["coverage"] != "full"
                    || !f["gaps"].as_array().is_some_and(Vec::is_empty)
                    || !f.get("rejected").is_some_and(Value::is_null)
            })
        {
            blockers.push(if label == "left" {
                "left_empty_or_partial"
            } else {
                "right_empty_or_partial"
            });
        }
    }
    if report["equal"] != true {
        blockers.push("position_free_fact_difference");
    }
    report["source_bound_profile_match"] = json!(blockers.is_empty());
    report["blockers"] = json!(blockers);
    report["source_sha256"] = json!(hash);
    report["producer_identity"] = json!([{"name":l.compiler,"version":l.compiler_version,"reported_revision":l.compiler_git_sha},
        {"name":r.compiler,"version":r.compiler_version,"reported_revision":r.compiler_git_sha}]);
    report["qualification"]=json!("position-free declared full profile only; independently executed pinned producer receipts, semantic completeness, source spans, guest behavior, and release qualification are not established");
    Ok(report)
}
