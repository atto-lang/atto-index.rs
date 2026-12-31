//! Backend-neutral declaration embedding inputs, not semantic equivalence proofs.
use crate::{err, facts, vector_snapshot::Input, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const TEMPLATE: &str = "atto-declaration-embedding-v1";
const MAX_FACT_BYTES: usize = 64 * 1024 * 1024;
const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
const MAX_SYMBOLS: usize = 10_000;

#[derive(Debug, PartialEq, Eq)]
pub struct SymbolInput {
    pub key: String,
    pub bytes: Vec<u8>,
}

impl SymbolInput {
    pub fn as_input(&self) -> Input<'_> {
        Input { kind:"symbol",key:&self.key,bytes:&self.bytes }
    }
}

fn string<'a>(row: &'a Value, field: &str) -> Result<&'a str> {
    row.get(field).and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .ok_or_else(|| format!("invalid declaration string: {field}"))
}

fn boolean(row: &Value, field: &str) -> Result<bool> {
    row.get(field).and_then(Value::as_bool).ok_or_else(|| format!("invalid declaration boolean: {field}"))
}

/// Source digest checked; compiler and Git provenance are caller obligations.
/// This narrow projection intentionally omits spans, producer identity and bodies.
pub fn declarations(facts_text: &str, source: &[u8]) -> Result<Vec<SymbolInput>> {
    if facts_text.len() > MAX_FACT_BYTES || source.len() > MAX_SOURCE_BYTES {
        return Err("declaration input exceeds budget".into());
    }
    let unit = facts::parse(facts_text)?;
    if unit.outcome != "accepted" || unit.diagnostic.is_some() || unit.sha256 != format!("{:x}",Sha256::digest(source)) {
        return Err("declaration source or outcome mismatch".into());
    }
    struct Decl<'a> {
        row: &'a Value,
        arity: u64,
        params: BTreeMap<u64, Value>,
    }
    let mut fns: BTreeMap<&str, Decl<'_>> = BTreeMap::new();
    for row in &unit.records {
        match row.get("kind").and_then(Value::as_str) {
            Some("function") => {
                let id = string(row,"id")?;
                let arity = row.get("arity").and_then(Value::as_u64).filter(|n| *n <= 1024).ok_or("invalid declaration arity")?;
                if fns.len() == MAX_SYMBOLS || fns.insert(id,Decl{row,arity,params:BTreeMap::new()}).is_some() {
                    return Err("duplicate or excessive declaration inventory".into());
                }
            }
            Some("binding") if row.get("role").and_then(Value::as_str) == Some("param") => {
                let owner = string(row,"fn")?;
                let decl = fns.get_mut(owner).ok_or("missing parameter owner")?;
                let idx = row.get("param_index").and_then(Value::as_u64).filter(|n| *n < decl.arity).ok_or("invalid parameter ordinal")?;
                let value = json!([string(row,"name")?,string(row,"type")?,boolean(row,"mutable")?]);
                if decl.params.insert(idx,value).is_some() { return Err("duplicate parameter ordinal".into()); }
            }
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(fns.len());
    let mut total_bytes = 0usize;
    for (id,decl) in fns {
        if decl.params.len() as u64 != decl.arity { return Err("incomplete parameter inventory".into()); }
        let key = serde_json::to_string(&[unit.path.as_str(),id]).map_err(err)?;
        if key.len() > 1024 { return Err("declaration key exceeds budget".into()); }
        let bytes = serde_json::to_vec(&json!([TEMPLATE,string(decl.row,"qname")?,string(decl.row,"owner")?,string(decl.row,"ret")?,boolean(decl.row,"suspends")?,decl.params.into_values().collect::<Vec<_>>()])).map_err(err)?;
        if bytes.len() > 1024*1024 { return Err("declaration input exceeds budget".into()); }
        total_bytes += bytes.len();
        if total_bytes > 32*1024*1024 { return Err("declaration output budget exceeded".into()); }
        out.push(SymbolInput {key,bytes});
    }
    Ok(out)
}
