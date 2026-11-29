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
        u.outcome == "accepted" && u.diagnostic.is_none() && !functions.is_empty()
            && functions.iter().all(|r| r["coverage"] == "full"
                && r["gaps"].as_array().is_some_and(Vec::is_empty)
                && r.get("rejected").is_some_and(Value::is_null))
            && full_profile_shape(u)
    };
    let distinct_producer_labels = canonical_producer(&left.compiler) && canonical_producer(&right.compiler)
        && left.compiler != right.compiler && !left.compiler_version.trim().is_empty()
        && !right.compiler_version.trim().is_empty();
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

#[derive(Debug, PartialEq, Eq)]
struct Declaration {
    qname: String,
    ret: String,
    parameters: BTreeMap<u64, (String, String)>,
    arity: u64,
}

fn required_string<'a>(v: &'a Value, field: &str) -> Result<&'a str> {
    v.get(field).and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing declaration field {field}"))
}

// Restricted portable scalar profile, not the language's general Unicode
// identifier grammar. Match the scalar declaration producer pilots.
fn portable_declaration_name(s: &str) -> bool {
    let mut b = s.bytes();
    s.len() <= 128
        && b.next().is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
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
        let arity = record["arity"].as_u64().filter(|n| *n <= 1024)
            .ok_or("invalid declaration arity")?;
        let ret = required_string(record, "ret")?;
        if record["owner"] != "top" || record["suspends"] != false
            || !matches!(ret, "int" | "bool" | "void")
            || id != format!("{qname}/{arity}")
            || !portable_declaration_name(qname)
            || !record.get("rejected").is_some_and(Value::is_null)
        {
            return Err(format!("unsupported declaration {id}"));
        }
        if out.insert(id.to_owned(), Declaration {
            qname: qname.to_owned(), ret: ret.to_owned(), arity,
            parameters: BTreeMap::new(),
        }).is_some() {
            return Err(format!("duplicate declaration {id}"));
        }
    }
    if out.is_empty() {
        return Err("empty declaration inventory".into());
    }
    for record in &unit.records {
        if record["kind"] != "binding" {
            continue;
        }
        // A non-parameter cannot conceal a parameter index from the
        // projection. Local bindings are allowed in fuller producers.
        match record["role"].as_str() {
            Some("param") => {}
            Some("local") if record.get("param_index").is_some_and(Value::is_null) => continue,
            _ => return Err("invalid binding role or parameter index in scalar declaration profile".into()),
        }
        let f = required_string(record, "fn")?;
        let declaration = out.get_mut(f).ok_or("parameter owner is missing")?;
        let name = required_string(record, "name")?;
        let ty = required_string(record, "type")?;
        let idx = record["param_index"].as_u64().filter(|n| *n < declaration.arity)
            .ok_or("parameter index outside arity")?;
        if !portable_declaration_name(name) || record["mutable"] != false || !matches!(ty, "int" | "bool")
            || required_string(record, "id")? != format!("{f}#{name}@0")
            || declaration.parameters.values().any(|(prior, _)| prior == name)
        {
            return Err(format!("unsupported or duplicate parameter for {f}"));
        }
        if declaration.parameters.insert(idx, (name.into(), ty.into())).is_some() {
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

// A shared declared-identity grammar for both parity profiles. This checks
// spelling only; it does not authenticate the producer or its revision.
fn canonical_producer(name: &str) -> bool {
    name.strip_prefix("atto-source.").is_some_and(|suffix| !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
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
    if l.compiler == r.compiler || !canonical_producer(&l.compiler) || !canonical_producer(&r.compiler)
        || l.compiler_version.trim().is_empty() || r.compiler_version.trim().is_empty()
    {
        return Err("declaration parity requires distinct canonical declared compiler identities and versions".into());
    }
    let a = declarations(&l)?;
    let b = declarations(&r)?;
    let differences: Vec<_> = a.keys().chain(b.keys())
        .collect::<std::collections::BTreeSet<_>>().into_iter()
        .filter(|id| a.get(*id) != b.get(*id))
        .cloned().collect();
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

// The legacy reader accepts some missing fields for diagnostic imports.
// Such streams cannot establish declared full-profile parity merely by
// matching one another. This is shape validation, not semantic completeness.
// Closed top-level scalar facts have no external method/actor endpoints.
// Validate each asserted interprocedural edge against a recorded call in
// the same lexical function and guard. This is not SSA or dominance proof:
// repeated assignments and distinct calls in one guard can share a key.
fn closed_scalar_edges(unit: &crate::facts::Unit) -> bool {
    use std::collections::BTreeSet;
    let mut functions = BTreeMap::new();
    let mut bindings = BTreeMap::new();
    for v in &unit.records {
        match v["kind"].as_str() {
            Some("function") => {
                if v["owner"] != "top" || !matches!(v["ret"].as_str(), Some("int" | "bool" | "void")) {
                    return true; // other profiles need their own endpoint rules
                }
                functions.insert(v["id"].as_str().unwrap(), v["arity"].as_u64().unwrap());
            }
            Some("binding") => {
                if !matches!(v["type"].as_str(), Some("int" | "bool")) {
                    return true;
                }
                bindings.insert(v["id"].as_str().unwrap(), v["fn"].as_str().unwrap());
            }
            Some("field_ref") => return true,
            _ => {}
        }
    }
    let mut returns = BTreeSet::new();
    let mut arguments = BTreeMap::new();
    for v in unit.records.iter().filter(|v| v["kind"] == "call") {
        let owner = v["fn"].as_str().unwrap();
        let callee = v["callee"].as_str().unwrap();
        let guard = v["guard"].as_str();
        let args = v["args"].as_array().unwrap();
        match v["call_kind"].as_str() {
            Some("call") if functions.get(callee) == Some(&(args.len() as u64)) => {}
            Some("builtin") if callee.strip_prefix("builtin:").is_some_and(|s| !s.is_empty()) => {}
            _ => return false,
        }
        if v["certainty"] != "EXACT" { return false; }
        returns.insert((owner, guard, format!("{callee}#return")));
        for (i, a) in args.iter().enumerate() {
            let reads = a["reads"].as_array().unwrap();
            let direct = a["direct"].as_bool().unwrap();
            if direct && reads.len() != 1 { return false; }
            let mut unique = BTreeSet::new();
            for r in reads {
                let src = r.as_str().unwrap();
                if !unique.insert(src) { return false; }
                *arguments.entry((owner, guard, format!("{callee}#param{i}"), src, direct)).or_insert(0usize) += 1;
            }
        }
    }
    for v in unit.records.iter().filter(|v| v["kind"] == "flow") {
        let owner = v["fn"].as_str().unwrap();
        let guard = v["guard"].as_str();
        let src = v["src"].as_str().unwrap();
        let dst = v["dst"].as_str().unwrap();
        let local = |key: &str| bindings.get(key) == Some(&owner);
        let local_dst = local(dst) || dst == format!("{owner}#return");
        let valid = match v["rel"].as_str() {
            Some("COPIED_FROM" | "DERIVED_FROM") => local(src) && local_dst,
            Some("RETURNED_FROM") => local_dst && returns.contains(&(owner, guard, src.to_owned())),
            Some("PASSED_AS" | "PASSED_DERIVED") => {
                let key = (owner, guard, dst.to_owned(), src, v["rel"] == "PASSED_AS");
                local(src) && arguments.get_mut(&key).is_some_and(|remaining| {
                    if *remaining == 0 { return false; }
                    *remaining -= 1;
                    true
                })
            },
            _ => false,
        };
        if !valid { return false; }
    }
    // Every recorded argument read requires exactly one matching flow, even
    // when identical calls share the same position-free caller/guard key.
    arguments.values().all(|n| *n == 0)
}

fn full_profile_shape(unit: &crate::facts::Unit) -> bool {
    fn nonempty(v: &Value, key: &str) -> bool {
        v.get(key).and_then(Value::as_str).is_some_and(|s| !s.is_empty())
    }
    fn nullable_string(v: &Value, key: &str) -> bool {
        v.get(key).is_some_and(|x| x.is_null() || x.as_str().is_some_and(|s| !s.is_empty()))
    }
    fn strings(v: &Value, key: &str) -> bool {
        v.get(key).and_then(Value::as_array).is_some_and(|a|
            a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty())))
    }
    fn unsigned(v: &Value, key: &str) -> bool {
        v.get(key).and_then(Value::as_u64).is_some()
    }
    fn boolean(v: &Value, key: &str) -> bool {
        v.get(key).and_then(Value::as_bool).is_some()
    }
    let mut bindings = std::collections::BTreeSet::new();
    let mut guards = std::collections::BTreeSet::new();
    for v in &unit.records {
        if !unsigned(v, "line") || !unsigned(v, "col") { return false; }
        let ok = match v["kind"].as_str() {
            Some("function") => ["id","qname","owner","ret"].iter().all(|k| nonempty(v,k))
                && unsigned(v,"arity") && unsigned(v,"end_line") && boolean(v,"suspends"),
            Some("binding") => ["id","fn","name","type","role"].iter().all(|k| nonempty(v,k))
                && boolean(v,"mutable") && v.get("param_index").is_some_and(|x| x.is_null() || x.as_u64().is_some())
                && bindings.insert(v["id"].as_str().unwrap_or_default()),
            Some("guard") => ["id","fn","form"].iter().all(|k| nonempty(v,k))
                && nullable_string(v,"parent") && unsigned(v,"arm") && v.get("text").and_then(Value::as_str).is_some()
                && strings(v,"reads") && strings(v,"negates") && guards.insert(v["id"].as_str().unwrap_or_default()),
            Some("ref") | Some("field_ref") => nonempty(v,"fn") && nonempty(v, if v["kind"]=="ref" {"binding"} else {"field"})
                && matches!(v["access"].as_str(),Some("read"|"write")) && nullable_string(v,"guard"),
            Some("call") => nonempty(v,"fn") && nonempty(v,"callee")
                && matches!(v["call_kind"].as_str(),Some("call"|"builtin"|"spawn"|"send"))
                && matches!(v["certainty"].as_str(),Some("EXACT"|"MAY"|"UNKNOWN"))
                && nullable_string(v,"guard") && v.get("args").and_then(Value::as_array)
                    .is_some_and(|a| a.iter().all(|x| strings(x,"reads") && boolean(x,"direct"))),
            Some("flow") => ["fn","src","dst","rel"].iter().all(|k| nonempty(v,k)) && nullable_string(v,"guard"),
            Some("site") => nonempty(v,"fn") && nullable_string(v,"guard"),
            _ => false,
        };
        if !ok { return false; }
    }
    // Resolve lexical references and guard dependencies after shape checks:
    // declaration order of records differs between producers. Never accept
    // a cross-function binding or guard just because both streams agree.
    // In the top-level callable profile arity counts explicit parameters.
    // Require the entire dense index inventory; a matching omitted or
    // duplicate parameter is not evidence of a complete profile.
    let mut top_params: BTreeMap<&str, (u64, std::collections::BTreeSet<u64>, std::collections::BTreeSet<&str>)> = BTreeMap::new();
    for v in &unit.records {
        if v["kind"] == "function" && v["owner"] == "top" {
            top_params.insert(v["id"].as_str().unwrap(),
                (v["arity"].as_u64().unwrap(), Default::default(), Default::default()));
        }
    }
    for v in &unit.records {
        if v["kind"] != "binding" { continue; }
        let Some((arity, indices, names)) = top_params.get_mut(v["fn"].as_str().unwrap()) else { continue };
        match v["role"].as_str() {
            Some("param") => {
                let Some(i) = v["param_index"].as_u64() else { return false };
                if i >= *arity || !indices.insert(i) || !names.insert(v["name"].as_str().unwrap()) {
                    return false;
                }
            }
            Some("local") if v["param_index"].is_null() => {}
            _ => return false,
        }
    }
    if top_params.values().any(|(arity, indices, _)| indices.len() as u64 != *arity) { return false; }
    let mut binding_owner = BTreeMap::new();
    let mut guard_owner = BTreeMap::new();
    for v in &unit.records {
        let owner = v["fn"].as_str().unwrap_or_default();
        match v["kind"].as_str() {
            Some("binding") => { binding_owner.insert(v["id"].as_str().unwrap_or_default(), owner); }
            Some("guard") => { guard_owner.insert(v["id"].as_str().unwrap_or_default(), owner); }
            _ => {}
        }
    }
    let mut pending = BTreeMap::<&str, usize>::new();
    let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
    for v in &unit.records {
        let owner = v["fn"].as_str().unwrap_or_default();
        let binding = |x: &Value| x.as_str().is_some_and(|k| binding_owner.get(k) == Some(&owner));
        let guard = |x: &Value| x.is_null() || x.as_str().is_some_and(|k| guard_owner.get(k) == Some(&owner));
        if let Some(g) = v.get("guard") {
            if !guard(g) { return false; }
        }
        match v["kind"].as_str() {
            Some("ref") if !binding(&v["binding"]) => return false,
            Some("call") => {
                for a in v["args"].as_array().unwrap() {
                    if !a["reads"].as_array().unwrap().iter().all(&binding) { return false; }
                }
            }
            Some("guard") => {
                if !v["reads"].as_array().unwrap().iter().all(&binding) || !guard(&v["parent"])
                    || !v["negates"].as_array().unwrap().iter().all(&guard) { return false; }
                let id = v["id"].as_str().unwrap();
                let deps: std::collections::BTreeSet<_> = v["parent"].as_str().into_iter()
                    .chain(v["negates"].as_array().unwrap().iter().filter_map(Value::as_str)).collect();
                pending.insert(id, deps.len());
                for d in deps { reverse.entry(d).or_default().push(id); }
            }
            _ => {}
        }
    }
    // Kahn's algorithm, iterative to avoid recursive stack exhaustion.
    let mut ready: Vec<_> = pending.iter().filter_map(|(&k,&n)| (n == 0).then_some(k)).collect();
    let mut visited = 0usize;
    while let Some(id) = ready.pop() {
        visited += 1;
        if let Some(children) = reverse.get(id) {
            for child in children {
                let count = pending.get_mut(*child).unwrap();
                *count -= 1;
                if *count == 0 { ready.push(*child); }
            }
        }
    }
    visited == pending.len() && closed_scalar_edges(unit)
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
    if !canonical_producer(&l.compiler) || !canonical_producer(&r.compiler) || l.compiler==r.compiler {
        blockers.push("distinct_producers_required");
    }
    if l.compiler_version.trim().is_empty() || r.compiler_version.trim().is_empty() {
        blockers.push("producer_version_required");
    }
    for (unit,label) in [(&l,"left"),(&r,"right")] {
        if !full_profile_shape(unit) {
            blockers.push(if label=="left"{"left_invalid_record_shape"}else{"right_invalid_record_shape"});
        }
        if unit.outcome!="accepted" || unit.diagnostic.is_some(){
            blockers.push(if label=="left"{"left_not_accepted"}else{"right_not_accepted"});
        }
        let functions:Vec<_>=unit.records.iter().filter(|v|v["kind"]=="function").collect();
        if functions.is_empty() || functions.iter().any(|f|f["coverage"]!="full"
            || !f["gaps"].as_array().is_some_and(Vec::is_empty)
            || !f.get("rejected").is_some_and(Value::is_null)){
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
