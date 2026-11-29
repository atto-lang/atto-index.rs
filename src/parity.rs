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

fn multiset(text: &str) -> Result<BTreeMap<String, i64>> {
    let unit = crate::facts::parse(text)?;
    let mut m = BTreeMap::new();
    let header = json!({"kind": "unit", "unit": unit.path, "source_sha256": unit.sha256, "outcome": unit.outcome});
    *m.entry(canonical(&header)).or_insert(0) += 1;
    for r in &unit.records {
        *m.entry(canonical(r)).or_insert(0) += 1;
    }
    Ok(m)
}

pub fn compare(left: &str, right: &str) -> Result<Value> {
    let (a, b) = (multiset(left)?, multiset(right)?);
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
        "by_kind": by_kind.iter().map(|(k, (l, r, m))| json!({"kind": k, "left": l, "right": r, "matched": m})).collect::<Vec<_>>(),
        "only_left": only_left, "only_right": only_right,
        "scope": "position-free facts; spans, condition text and producer identity are not compared",
    }))
}

/// Evidence admission for the *declared position-free profile*, not compiler
/// attestation. The caller supplies independently acquired exact source bytes.
/// A match between two rejected, empty, partial, or same-producer streams is
/// useful for diagnosis but cannot count as accepted cross-backend parity.
pub fn compare_source_bound(left:&str,right:&str,source:&[u8])->Result<Value>{
    let l=crate::facts::parse(left)?;
    let r=crate::facts::parse(right)?;
    let hash=crate::update::hex_sha256(source);
    let mut report=compare(left,right)?;
    let mut blockers=Vec::new();
    if l.sha256!=hash || r.sha256!=hash {blockers.push("source_digest_mismatch");}
    if l.compiler.trim().is_empty() || r.compiler.trim().is_empty() || l.compiler==r.compiler {
        blockers.push("distinct_producers_required");
    }
    if l.compiler_version.trim().is_empty() || r.compiler_version.trim().is_empty() {
        blockers.push("producer_version_required");
    }
    for (unit,label) in [(&l,"left"),(&r,"right")] {
        if unit.outcome!="accepted" || unit.diagnostic.is_some(){
            blockers.push(if label=="left"{"left_not_accepted"}else{"right_not_accepted"});
        }
        let functions:Vec<_>=unit.records.iter().filter(|v|v["kind"]=="function").collect();
        if functions.is_empty() || functions.iter().any(|f|f["coverage"]!="full"
            || !f["gaps"].as_array().is_some_and(Vec::is_empty)
            || !f["rejected"].is_null()){
            blockers.push(if label=="left"{"left_empty_or_partial"}else{"right_empty_or_partial"});
        }
    }
    if report["equal"]!=true {blockers.push("position_free_fact_difference");}
    report["source_bound_profile_match"]=json!(blockers.is_empty());
    report["blockers"]=json!(blockers);
    report["source_sha256"]=json!(hash);
    report["producer_identity"]=json!([{"name":l.compiler,"version":l.compiler_version,"reported_revision":l.compiler_git_sha},
        {"name":r.compiler,"version":r.compiler_version,"reported_revision":r.compiler_git_sha}]);
    report["qualification"]=json!("position-free declared full profile only; independently executed pinned producer receipts, semantic completeness, source spans, guest behavior, and release qualification are not established");
    Ok(report)
}
