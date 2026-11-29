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
        let functions: Vec<_> = u.records.iter().filter(|r| r["kind"] == "function").collect();
        u.outcome == "accepted" && !functions.is_empty()
            && functions.iter().all(|r| r["coverage"] == "full"
                && r["gaps"].as_array().is_some_and(Vec::is_empty))
    };
    let distinct_producer_labels = !left.compiler.is_empty() && !right.compiler.is_empty()
        && left.compiler != right.compiler;
    let matching_source_claim = left.path == right.path && left.sha256 == right.sha256
        && left.sha256.len() == 64 && left.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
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
        "full_declared_profile": full_declared_profile,
        "parity_candidate": equal && distinct_producer_labels && matching_source_claim && full_declared_profile,
        "parity_certified": false,
        "by_kind": by_kind.iter().map(|(k, (l, r, m))| json!({"kind": k, "left": l, "right": r, "matched": m})).collect::<Vec<_>>(),
        "only_left": only_left, "only_right": only_right,
        "scope": "position-free facts; spans, condition text and producer identity are not compared",
    }))
}
