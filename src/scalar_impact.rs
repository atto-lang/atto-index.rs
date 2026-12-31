//! First-round caller invalidation for trusted oresc --describe-header output.
//! Never authorizes artifact loading or infers completeness of supplied edges.
use crate::{
    dependencies::{round_frontier, Dependency, Dimension, Entry, Fingerprints, Manifest},
    strict_json,
    update::hex_sha256,
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
};

const LIMIT: u64 = 1024 * 1024;
fn read(path: &str) -> Result<String> {
    let mut text = String::new();
    let file = File::open(path).map_err(crate::err)?;
    if !file.metadata().map_err(crate::err)?.is_file() {
        return Err("expected regular impact input".into());
    }
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(crate::err)?;
    if text.len() as u64 > LIMIT {
        return Err("impact input too large".into());
    }
    Ok(text)
}
pub fn run(args: &[String]) -> Result<Value> {
    let [before, after, callers] = args else {
        return Err("usage: atto-index scalar-impact BEFORE_JSON AFTER_JSON CALLERS_JSON".into());
    };
    plan(&read(before)?, &read(after)?, &read(callers)?)
}
fn parse(text: &str, schema: &str, fields: usize) -> Result<Value> {
    if text.len() as u64 > LIMIT {
        return Err("impact input too large".into());
    }
    let v = strict_json::parse(text).map_err(crate::err)?;
    if v["schema"] != schema || v.as_object().map(|o| o.len()) != Some(fields) {
        return Err("invalid scalar impact schema".into());
    }
    Ok(v)
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .ok_or_else(|| format!("invalid {key}"))
}
fn report(text: &str) -> Result<(Value, BTreeMap<String, Fingerprints>)> {
    let v = parse(text, "atto-scalar-declarations-v1", 6)?;
    let module = v["module"]
        .as_str()
        .filter(|m| m.len() <= 255 && !m.chars().any(char::is_control))
        .ok_or("invalid module")?;
    let id = json!([
        field(&v, "provider")?,
        field(&v, "package")?,
        module,
        field(&v, "target")?
    ]);
    let exports = v["exports"]
        .as_object()
        .filter(|e| !e.is_empty() && e.len() <= 128)
        .ok_or("invalid exports")?;
    let mut result = BTreeMap::new();
    for (name, d) in exports {
        if name.is_empty()
            || name.len() > 128
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || d.as_object().map(|o| o.len()) != Some(4)
        {
            return Err("invalid scalar declaration".into());
        }
        let semantic = field(d, "semantic_sha256")?;
        let abi = field(d, "abi_sha256")?;
        for digest in [semantic, abi] {
            if digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            {
                return Err("invalid declaration digest".into());
            }
        }
        let c = &d["contract"];
        let arity = c["parameters"]
            .as_array()
            .map(Vec::len)
            .filter(|a| *a <= 16)
            .ok_or("invalid scalar arity")?;
        if *c
            != json!({"parameters":vec!["checked-i64-by-value";arity],"result":"checked-i64-by-value","execution":"synchronous","blocking":false,"heap":false,"may_trap":true,"borrows":false,"callbacks":false})
        {
            return Err("unsupported scalar contract".into());
        }
        let symbol = field(d, "symbol")?;
        // Include the facts alongside their digests so inconsistent changes
        // cannot silently preserve a consumer dependency.
        result.insert(
            name.clone(),
            Fingerprints::new(
                json!([semantic, c]).to_string().as_bytes(),
                json!([abi, symbol]).to_string().as_bytes(),
                b"scalar-v1",
            ),
        );
    }
    Ok((id, result))
}

pub fn plan(before: &str, after: &str, callers: &str) -> Result<Value> {
    let (id, old) = report(before)?;
    let (next_id, new) = report(after)?;
    if id != next_id {
        return Err("different scalar module identities".into());
    }
    let edges = parse(callers, "atto-scalar-callers-v1", 3)?;
    if edges["before_sha256"] != hex_sha256(before.as_bytes()) {
        return Err("stale caller snapshot".into());
    }
    let callers = edges["callers"]
        .as_object()
        .filter(|c| !c.is_empty() && c.len() <= 4096)
        .ok_or("invalid caller set")?;
    let mut manifest = Manifest::new();
    let mut replacements = BTreeMap::new();
    for (name, fp) in &old {
        let key = format!("export:{name}");
        manifest.insert(
            key.clone(),
            Entry {
                fingerprints: fp.clone(),
                dependencies: BTreeSet::new(),
            },
        );
        replacements.insert(key, new.get(name).cloned());
    }
    let mut count = 0;
    for (caller, uses) in callers {
        if caller.is_empty() || caller.len() > 512 || caller.chars().any(char::is_control) {
            return Err("invalid caller".into());
        }
        let uses = uses
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= old.len())
            .ok_or("invalid consumed names")?;
        count += uses.len();
        if count > 16384 {
            return Err("too many scalar edges".into());
        }
        for (prefix, dimension) in [
            ("check:", Dimension::Interface),
            ("emit:", Dimension::Implementation),
        ] {
            let mut deps = BTreeSet::new();
            for value in uses {
                let name = value.as_str().ok_or("invalid name")?;
                let f = old.get(name).ok_or("unknown consumed declaration")?;
                let consumed = if dimension == Dimension::Interface {
                    &f.interface
                } else {
                    &f.implementation
                };
                if !deps.insert(Dependency {
                    target: format!("export:{name}"),
                    dimension,
                    consumed: consumed.clone(),
                }) {
                    return Err("duplicate consumed declaration".into());
                }
            }
            manifest.insert(
                format!("{prefix}{caller}"),
                Entry {
                    fingerprints: Fingerprints::new(
                        caller.as_bytes(),
                        prefix.as_bytes(),
                        b"scalar-v1",
                    ),
                    dependencies: deps,
                },
            );
        }
    }
    let pending = round_frontier(&manifest, &replacements)?;
    let checks: BTreeSet<_> = pending
        .iter()
        .filter_map(|id| id.strip_prefix("check:"))
        .collect();
    let emit: BTreeSet<_> = pending
        .iter()
        .filter_map(|id| id.strip_prefix("emit:"))
        .collect();
    let rebuild: BTreeSet<_> = checks.union(&emit).copied().collect();
    Ok(
        json!({"schema":"atto-scalar-impact-v1","identity":id,"recheck":checks,"recompile":rebuild,"after_sha256":hex_sha256(after.as_bytes())}),
    )
}
