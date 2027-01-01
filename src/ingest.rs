//! Replace one unit's facts atomically.
//!
//! Local keys emitted by a compiler (`process/1#payable@0`, `process/1/g0`,
//! `field:Counter.total`) are qualified with the unit path
//! (`src/pay.atto::process/1#payable@0`). `builtin:` keys are global.
//! Parameter bindings additionally get a `BINDS_PARAM` flow from the callee's
//! `#paramN` port, which is what callers' `PASSED_AS` edges point at; that is
//! the join that makes value lineage interprocedural.

use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::facts::Unit;
use crate::store::Store;
use crate::{err, Result};

pub fn qualify(unit: &str, key: &str) -> String {
    if key.starts_with("builtin:") || key.contains("::") {
        key.to_string()
    } else {
        format!("{unit}::{key}")
    }
}

fn q_opt(unit: &str, v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(|s| qualify(unit, s))
}

fn st<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn int(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

fn qualify_list(unit: &str, v: &Value, k: &str) -> String {
    let items: Vec<Value> = v
        .get(k)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|s| Value::String(qualify(unit, s)))
                .collect()
        })
        .unwrap_or_default();
    Value::Array(items).to_string()
}

fn dependencies_json(unit: &Unit) -> Value {
    unit.dependencies
        .iter()
        .map(|d| serde_json::json!({"unit": d.unit, "sha256": d.sha256}))
        .collect()
}

/// Imported files each unit was checked against: `importer -> file -> hash`.
/// A hash is `None` when the file could not be read at the time.
pub type Dependencies = std::collections::BTreeMap<String, std::collections::BTreeMap<String, Option<String>>>;

pub fn unit_dependencies(conn: &rusqlite::Connection) -> Result<Dependencies> {
    let mut st = conn
        .prepare("SELECT u.path,d.path,d.sha256 FROM unit_dependencies d JOIN units u ON u.id=d.unit_id")
        .map_err(err)?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))
        .map_err(err)?;
    let mut out = Dependencies::new();
    for row in rows {
        let (unit, file, sha256) = row.map_err(err)?;
        out.entry(unit).or_default().insert(file, sha256);
    }
    Ok(out)
}

fn save_dependencies(tx: &rusqlite::Transaction<'_>, uid: i64, unit: &Unit) -> Result<()> {
    tx.execute("DELETE FROM unit_dependencies WHERE unit_id=?1", [uid]).map_err(err)?;
    for d in &unit.dependencies {
        tx.execute(
            "INSERT INTO unit_dependencies(unit_id,path,sha256) VALUES(?1,?2,?3)",
            params![uid, d.unit, d.sha256],
        )
        .map_err(err)?;
    }
    Ok(())
}

// Canonical multiset digest: record ordering is irrelevant, multiplicity is not.
// This is an integrity receipt, not a compiler proof.
fn fact_receipt(unit: &Unit) -> Result<String> {
    crate::facts::validate_source_identity(unit)?;
    // A unit declares and owns only local keys. Its calls and the lineage
    // through them may leave the unit, but only into a file whose content the
    // unit is pinned to: `update` re-checks the unit when that file changes.
    fn local(v: &Value) -> Result<()> {
        if let Some(s) = v.as_str() {
            if s.contains("::") {
                return Err("qualified key requires linked dependency manifest".into());
            }
        } else if let Some(a) = v.as_array() {
            for item in a {
                local(item)?;
            }
        }
        Ok(())
    }
    let linked = |v: &Value| -> Result<()> {
        let Some((file, key)) = v.as_str().and_then(|s| s.split_once("::")) else {
            return Ok(());
        };
        if key.is_empty()
            || key.contains("::")
            || !unit.dependencies.iter().any(|d| d.unit == file && d.sha256.is_some())
        {
            return Err("qualified key requires linked dependency manifest".into());
        }
        Ok(())
    };
    for record in &unit.records {
        crate::facts::validate_semantic_fields(record)?;
        for field in [
            "id", "fn", "binding", "field", "guard", "parent", "reads", "negates",
        ] {
            if let Some(v) = record.get(field) {
                local(v)?;
            }
        }
        for field in ["callee", "src", "dst"] {
            if let Some(v) = record.get(field) {
                linked(v)?;
            }
        }
        if let Some(args) = record.get("args").and_then(Value::as_array) {
            for arg in args {
                if let Some(v) = arg.get("reads") {
                    local(v)?;
                }
            }
        }
    }
    let mut records = unit
        .records
        .iter()
        .map(serde_json::to_string)
        .collect::<serde_json::Result<Vec<_>>>()
        .map_err(err)?;
    records.sort();
    let mut parts = serde_json::json!([unit.outcome, unit.diagnostic, unit.lines, records]);
    // Appended only when present, so receipts of closed units never change.
    if let (Some(parts), false) = (parts.as_array_mut(), unit.dependencies.is_empty()) {
        parts.push(dependencies_json(unit));
    }
    let bytes = serde_json::to_vec(&parts).map_err(err)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
fn same_facts(tx: &rusqlite::Transaction<'_>, unit: &Unit, source: Option<&str>) -> Result<bool> {
    if let Some(source) = source {
        if crate::update::hex_sha256(source.as_bytes()) != unit.sha256 {
            return Err("ingest source hash mismatch".into());
        }
    }
    let prior:Option<(String,Option<String>)>=tx.query_row(
        "SELECT r.fact_sha256,u.source FROM units u JOIN unit_fact_receipts r ON r.unit_id=u.id WHERE u.path=?1 AND u.sha256=?2 AND u.compiler=?3 AND u.compiler_version=?4 AND u.compiler_git_sha IS ?5 AND u.schema=?6",
        params![unit.path,unit.sha256,unit.compiler,unit.compiler_version,unit.compiler_git_sha,crate::facts::SCHEMA],
        |r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    if let Some((digest, old_source)) = prior {
        // Different imported content may honestly change what a unit means.
        let old = unit_dependencies_of(tx, &unit.path)?;
        let new = unit.dependencies.iter().map(|d| (d.unit.clone(), d.sha256.clone())).collect();
        if old != new {
            return Ok(false);
        }
        if digest != fact_receipt(unit)? {
            return Err("same source/compiler identity supplied divergent semantic facts".into());
        }
        return Ok(old_source.as_deref() == source
            && crate::diagnostics::reusable(tx, unit, &digest)?);
    }
    Ok(false)
}

fn unit_dependencies_of(
    tx: &rusqlite::Transaction<'_>,
    path: &str,
) -> Result<std::collections::BTreeMap<String, Option<String>>> {
    let mut st = tx
        .prepare("SELECT d.path,d.sha256 FROM unit_dependencies d JOIN units u ON u.id=d.unit_id WHERE u.path=?1")
        .map_err(err)?;
    let rows = st.query_map([path], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

// Local parsed-fact retention only; this is not the canonical remote wire format.
// Preserve producer record order and multiplicity. Exclude rejected units and
// diagnostics until their disclosure contract is defined. No raw source field.
fn local_bundle(unit: &Unit) -> Result<Option<Vec<u8>>> {
    if unit.outcome != "accepted" || unit.diagnostic.is_some() {
        return Ok(None);
    }
    const LIMIT: usize = 64 * 1024 * 1024;
    let mut header = serde_json::json!({
        "kind":"unit", "schema":crate::facts::SCHEMA, "unit":unit.path,
        "source_sha256":unit.sha256, "compiler":unit.compiler,
        "compiler_version":unit.compiler_version, "compiler_git_sha":unit.compiler_git_sha,
        "outcome":unit.outcome, "lines":unit.lines
    });
    if !unit.dependencies.is_empty() {
        header["dependencies"] = dependencies_json(unit);
    }
    let mut payload = Vec::new();
    for value in std::iter::once(&header).chain(unit.records.iter()) {
        let line = serde_json::to_vec(value).map_err(err)?;
        if line.len() >= LIMIT || payload.len() > LIMIT - line.len() - 1 {
            return Ok(None);
        }
        payload.extend_from_slice(&line);
        payload.push(b'\n');
    }
    Ok(Some(payload))
}
// A byte hash alone cannot bind a retained bundle to the indexed semantic
// inventory. Reparse, compare every identity field and compare the multiset
// receipt. Canonical reserialization also denies duplicate JSON keys or
// unknown header metadata that the normal facts parser might ignore.
fn decode_local_bundle(digest:&str,payload:&[u8])->Result<Unit> {
    if payload.is_empty() || payload.len()>64*1024*1024 ||
        digest!=format!("{:x}",Sha256::digest(payload)) {
        return Err("retained local bundle digest or size mismatch".into());
    }
    let decoded=crate::facts::parse(std::str::from_utf8(payload).map_err(err)?)?;
    if local_bundle(&decoded)?.as_deref()!=Some(payload) {
        return Err("retained local bundle noncanonical encoding".into());
    }
    Ok(decoded)
}
fn validate_local_bundle(unit:&Unit,digest:&str,payload:&[u8])->Result<()> {
    let decoded=decode_local_bundle(digest,payload)?;
    if decoded.path!=unit.path || decoded.sha256!=unit.sha256 ||
        decoded.compiler!=unit.compiler || decoded.compiler_version!=unit.compiler_version ||
        decoded.compiler_git_sha!=unit.compiler_git_sha ||
        decoded.outcome!="accepted" || unit.outcome!="accepted" ||
        decoded.diagnostic.is_some() || unit.diagnostic.is_some() ||
        fact_receipt(&decoded)?!=fact_receipt(unit)? {
        return Err("retained local bundle identity or semantic receipt mismatch".into());
    }
    Ok(())
}

fn retain_local_bundle(tx: &rusqlite::Transaction<'_>, uid: i64, unit: &Unit) -> Result<()> {
    // Preserve the producer's original record ordering on a semantic no-op,
    // but never silently accept a corrupted or misbound retained bundle.
    // Check SQL length before copying a BLOB into the host.
    let length: Option<i64> = tx.query_row(
        "SELECT length(payload) FROM unit_local_fact_bundles WHERE unit_id=?1",
        [uid], |r|r.get(0)).optional().map_err(err)?;
    if let Some(length) = length {
        if !(1..=64*1024*1024).contains(&length) {
            return Err("retained local bundle size invalid".into());
        }
        let (digest,payload):(String,Vec<u8>)=tx.query_row(
            "SELECT payload_sha256,payload FROM unit_local_fact_bundles WHERE unit_id=?1",
            [uid], |r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        validate_local_bundle(unit,&digest,&payload)?;
        return Ok(());
    }
    if let Some(payload) = local_bundle(unit)? {
        let digest = format!("{:x}", Sha256::digest(&payload));
        tx.execute(
            "INSERT INTO unit_local_fact_bundles(unit_id,payload_sha256,payload) VALUES(?1,?2,?3)",
            params![uid,digest,payload]).map_err(err)?;
    }
    Ok(())
}
fn retain_existing_local_bundle(tx: &rusqlite::Transaction<'_>, unit: &Unit) -> Result<()> {
    let uid: i64 = tx.query_row("SELECT id FROM units WHERE path=?1", [&unit.path], |r|r.get(0)).map_err(err)?;
    retain_local_bundle(tx,uid,unit)
}

/// Trusted local host read only. No remote authorization or source-disclosure
/// policy is implied. Caller pins a generation and exact source/fact digests.
/// All rows are read in one snapshot; absence of the unit or payload is an
/// explicit miss, while corruption and pin mismatch are errors.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct LocalBundle {
    pub payload_sha256:String,
    pub payload:Vec<u8>,
}
pub fn read_local_bundle(store:&Store,path:&str,generation:i64,source_sha256:&str,facts_sha256:&str)->Result<Option<LocalBundle>> {
    crate::facts::validate_unit_path(path)?;
    for digest in [source_sha256,facts_sha256] {
        if digest.len()!=64 || !digest.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)){
            return Err("invalid local bundle pin".into());
        }
    }
    store.read_snapshot(|s|{
        if s.generation()?!=generation{return Err("stale local bundle generation".into());}
        let meta:Option<(i64,String,String,String,Option<String>,String,String,Option<String>,i64,Option<String>,Option<i64>)>=s.conn.query_row(
            "SELECT u.id,u.sha256,u.compiler,u.compiler_version,u.compiler_git_sha,u.schema,u.outcome,u.diagnostic,u.lines,r.fact_sha256,length(b.payload) FROM units u LEFT JOIN unit_fact_receipts r ON r.unit_id=u.id LEFT JOIN unit_local_fact_bundles b ON b.unit_id=u.id WHERE u.path=?1",
            [path],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?,r.get(10)?))).optional().map_err(err)?;
        let Some((id,source,compiler,version,git,schema,outcome,diagnostic,lines,facts,length))=meta else{return Ok(None)};
        if source!=source_sha256 || facts.as_deref()!=Some(facts_sha256) || schema!=crate::facts::SCHEMA{
            return Err("local bundle pin or schema mismatch".into());
        }
        let Some(length)=length else{return Ok(None)};
        if outcome!="accepted"||diagnostic.is_some()||!(1..=64*1024*1024).contains(&length){
            return Err("invalid retained local bundle inventory".into());
        }
        let (digest,payload):(String,Vec<u8>)=s.conn.query_row(
            "SELECT payload_sha256,payload FROM unit_local_fact_bundles WHERE unit_id=?1",
            [id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        let decoded=decode_local_bundle(&digest,&payload)?;
        if decoded.path!=path||decoded.sha256!=source||decoded.compiler!=compiler||
            decoded.compiler_version!=version||decoded.compiler_git_sha!=git||
            decoded.lines!=lines||fact_receipt(&decoded)?!=facts_sha256 {
            return Err("retained local bundle does not match pinned inventory".into());
        }
        Ok(Some(LocalBundle{payload_sha256:digest,payload}))
    })
}

pub struct IngestStats {
    pub path: String,
    pub rows: usize,
    pub generation: i64,
}

/// Replace (or insert) `unit` in one transaction. `source` is stored for
/// snippets; `size`/`mtime_ns` are the stat fast path for `update`.
pub fn replace_unit(
    store: &mut Store,
    unit: &Unit,
    source: Option<&str>,
    size: i64,
    mtime_ns: i64,
) -> Result<IngestStats> {
    let base = store.generation()?;
    let tx = store
        .conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let sample = crate::scan_admission::WriteSample::begin(&tx);

    validate_generation(&tx, base)?;
    if same_facts(&tx,unit,source)?{
        retain_existing_local_bundle(&tx,unit)?;

        crate::scan_admission::WriteSample::commit(sample, tx)?.observe(store);
        return Ok(IngestStats {
            path: unit.path.clone(),
            rows: 0,
            generation: base,
        });
    }
    let generation = successor(base)?;
    let rows = insert_unit(&tx, unit, source, size, mtime_ns, generation)?;
    tx.execute("DELETE FROM meta WHERE key='refresh_identity_v1'", [])
        .map_err(err)?;
    tx.execute(
        "UPDATE meta SET value=?1 WHERE key='generation'",
        params![generation.to_string()],
    )
    .map_err(err)?;
    crate::scan_admission::WriteSample::commit(sample, tx)?.observe(store);
    Ok(IngestStats {
        path: unit.path.clone(),
        rows,
        generation,
    })
}

fn validate_generation(tx: &rusqlite::Transaction<'_>, base: i64) -> Result<()> {
    let g: String = tx
        .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    if Store::parse_generation(&g)? != base {
        return Err("index changed during refresh; retry".into());
    }
    Ok(())
}

fn successor(base: i64) -> Result<i64> {
    base.checked_add(1)
        .ok_or_else(|| "index generation overflow".into())
}

pub struct PreparedUnit {
    pub unit: Unit,
    pub source: String,
    pub size: i64,
    pub mtime_ns: i64,
}

/// Publish changed units and deletions in one CAS-guarded transaction.
pub fn apply_refresh(
    store: &mut Store,
    base: i64,
    units: &[PreparedUnit],
    removed: &[String],
) -> Result<(usize, usize, i64)> {
    apply_refresh_with_identity(store, base, units, removed, None)
}

pub fn apply_refresh_with_identity(store:&mut Store,base:i64,units:&[PreparedUnit],removed:&[String],identity:Option<&str>)->Result<(usize,usize,i64)>{
    let tx=store.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let sample = crate::scan_admission::WriteSample::begin(&tx);
    let result=apply_refresh_in_tx(&tx,base,units,removed,identity)?;
    crate::scan_admission::WriteSample::commit(sample, tx)?.observe(store);
    Ok(result)
}
/// Report changes from the same transaction as publication. Combined refresh
/// callers retain their existing manifest checks and use the same insert path.
pub fn refresh_report(
    store: &mut Store, base: i64, units: &[PreparedUnit], removed: &[String], identity: Option<&str>,
) -> Result<(usize,usize,i64,Value)> {
    refresh_with_exports(store,base,units,removed,identity,&crate::package_scopes::Map::new())
}

pub(crate) fn refresh_with_exports(
    store: &mut Store, base: i64, units: &[PreparedUnit], removed: &[String], identity: Option<&str>,
    exports: &crate::package_scopes::Map,
) -> Result<(usize,usize,i64,Value)> {
    refresh_cached(store,base,units,removed,identity,exports,&crate::package_scopes::Cache::default())
}

pub(crate) fn refresh_cached(
    store:&mut Store, base:i64, units:&[PreparedUnit], removed:&[String], identity:Option<&str>,
    exports:&crate::package_scopes::Map, cache:&crate::package_scopes::Cache,
) -> Result<(usize,usize,i64,Value)> {
    let tx=rusqlite::Transaction::new_unchecked(&store.conn,rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    validate_generation(&tx,base)?;
    let prior=crate::package_scopes::current(&tx)?;
    let mut paths:std::collections::BTreeSet<_>=units.iter().map(|u|u.unit.path.as_str()).chain(removed.iter().map(String::as_str)).collect();
    for path in prior.keys().chain(exports.keys()) {
        if prior.get(path)!=exports.get(path) { paths.insert(path.as_str()); }
    }
    let before=crate::diagnostic_scope::members(&tx,&paths)?;
    let old_calls=crate::diagnostic_scope::exact_calls(&tx,&paths)?;
    let old:Option<String>=tx.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'",[],|r|r.get(0)).optional().map_err(err)?;
    let reset=identity.is_none() || old.as_deref()!=identity;
    let eligible:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM dep_snapshot_v1 WHERE singleton=1 AND fact_generation=?1)",[base],|r|r.get(0)).map_err(err)?;
    let manifest=eligible && !reset && !before.is_empty() &&
        crate::dependency_store::current_in_snapshot(store)?.is_some();
    let (mut rows,deleted,mut generation)=apply_refresh_in_tx(&tx,base,units,removed,identity)?;
    // Cache-only repairs do not change the semantic generation.
    let cache_writes=cache.publish(&tx)?;
    let writes=crate::package_scopes::publish(&tx,&prior,exports,&paths)?;
    rows+=writes;
    if writes>0 && generation==base {
        generation=successor(base)?;
        tx.execute("UPDATE meta SET value=?1 WHERE key='generation'",[generation.to_string()]).map_err(err)?;
    }
    let mut report=if base==generation {
        serde_json::json!({"scope_count":0,"scopes":[],"complete":false})
    } else {
        let after=crate::diagnostic_scope::members(&tx,&paths)?;
        let new_calls=crate::diagnostic_scope::exact_calls(&tx,&paths)?;
        crate::diagnostic_scope::impact(&tx,base,&before,&after,&old_calls,&new_calls,reset,manifest)?
    };
    report["manifest_cache_writes"]=serde_json::json!(cache_writes);
    report["export_writes"]=serde_json::json!(writes);
    tx.commit().map_err(err)?;
    Ok((rows,deleted,generation,report))
}

pub(crate) fn apply_refresh_in_tx(tx:&rusqlite::Transaction<'_>,base:i64,units:&[PreparedUnit],removed:&[String],identity:Option<&str>)->Result<(usize,usize,i64)>{

    let mut seen = std::collections::BTreeSet::new();
    for p in units {
        if !seen.insert(p.unit.path.as_str()) {
            return Err("duplicate refresh unit".into());
        }
        if crate::update::hex_sha256(p.source.as_bytes()) != p.unit.sha256 {
            return Err("refresh source hash mismatch".into());
        }
    }
    for p in removed {
        if !seen.insert(p.as_str()) {
            return Err("duplicate refresh deletion".into());
        }
    }

    validate_generation(tx, base)?;
    let existing:Option<String>=tx.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'",[],|r|r.get(0)).optional().map_err(err)?;
    let identity_changed=identity.is_some() && existing.as_deref()!=identity;
    if seen.is_empty() && !identity_changed {return Ok((0,0,base));}

    if identity_changed {
        let mut stmt = tx.prepare("SELECT path FROM units").map_err(err)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        for path in rows {
            if !seen.contains(path.map_err(err)?.as_str()) {
                return Err(
                    "compiler identity change must replace or remove every existing unit".into(),
                );
            }
        }
    }
    let mut rows = 0usize;
    let mut changed = identity_changed;
    for p in units {

        if !identity_changed && same_facts(tx,&p.unit,Some(&p.source))?{
            retain_existing_local_bundle(tx,&p.unit)?;

            continue;
        }
        changed = true;
        if identity.is_some() && !identity_changed {
            if let Some(n)=retain_function_rows(tx,p,successor(base)?)? {
                rows+=n;
                continue;
            }
        }
        rows += insert_unit(
            tx,
            &p.unit,
            Some(&p.source),
            p.size,
            p.mtime_ns,
            successor(base)?,
        )?;
    }
    let mut deleted = 0usize;
    for p in removed {
        let n = tx
            .execute("DELETE FROM units WHERE path=?1", params![p])
            .map_err(err)?;
        if n != 1 {
            return Err(format!("refresh deletion missing: {p}"));
        }
        deleted += n;
        changed = true;
    }
    if !changed {return Ok((0,0,base));}
    let generation = successor(base)?;
    if let Some(identity)=identity {
        if identity_changed {tx.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[identity]).map_err(err)?;}
    }else{tx.execute("DELETE FROM meta WHERE key='refresh_identity_v1'",[]).map_err(err)?;}

    tx.execute(
        "UPDATE meta SET value=?1 WHERE key='generation'",
        params![generation.to_string()],
    )
    .map_err(err)?;

    Ok((rows, deleted, generation))
}

// All cascading children of units except the receipt, which owns diagnostics.
// The schema assertion below guards against missing new projections.
const UNIT_PROJECTIONS: &[&str] = &[
    "functions", "bindings", "refs", "field_refs", "calls", "flows", "guards",
    "sites", "site_keys", "vectors", "unit_local_fact_bundles", "error_inventory_v1", "function_fact_receipts_v1",
    // Code map and operational signals (main); their FTS rows are cleared by
    // triggers on code_scans_v1 / code_symbols_v1 deletes.
    "code_scans_v1", "code_symbols_v1", "code_links_v1", "code_uses_v1",
    "op_scans_v1", "op_functions_v1", "op_sites_v1", "op_calls_v1",
    // Imports this unit was checked against; save_dependencies rewrites them.
    "unit_dependencies",
];

#[test]
fn retained_unit_accounts_for_every_projection() {
    let store = Store::open_memory().unwrap();
    let mut stmt = store.conn.prepare(
        "SELECT s.name FROM sqlite_schema s JOIN pragma_foreign_key_list(s.name) f
         WHERE s.type='table' AND f.[table]='units' ORDER BY s.name"
    ).unwrap();
    let actual = stmt.query_map([], |r| r.get::<_,String>(0)).unwrap()
        .collect::<rusqlite::Result<Vec<_>>>().unwrap();
    let mut expected = UNIT_PROJECTIONS.to_vec();
    expected.push("unit_fact_receipts");
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

// Each digest includes all compiler-emitted rows owned by a function,
// including positions and multiplicity. No source-text or prefix heuristic.
// Reuse requires a full fresh compilation; this is storage retention only.
fn function_receipts(unit:&Unit)->Result<Option<std::collections::BTreeMap<String,String>>>{
    use std::collections::BTreeMap;
    if unit.outcome!="accepted" || unit.diagnostic.is_some(){return Ok(None);}
    let mut groups:BTreeMap<String,Vec<String>>=BTreeMap::new();
    for v in &unit.records{
        if st(v,"kind")=="function"{
            let id=st(v,"id");
            if id.is_empty() || id.starts_with("builtin:") || id.contains("::") ||
                st(v,"coverage")!="full" || !v["gaps"].as_array().is_some_and(Vec::is_empty)
                || !v["rejected"].is_null(){return Ok(None);}
            if groups.insert(id.to_owned(),Vec::new()).is_some(){return Err("duplicate function identity".into());}
        }
    }
    if groups.is_empty(){return Ok(None);}
    for v in &unit.records{
        let owner=if st(v,"kind")=="function"{st(v,"id")}else{st(v,"fn")};
        groups.get_mut(owner).ok_or("fact lacks declared owner")?.push(serde_json::to_string(v).map_err(err)?);
    }
    let mut result=BTreeMap::new();
    for (id,mut records) in groups{
        records.sort();
        let bytes=serde_json::to_vec(&("atto-function-facts-v1",&id,records)).map_err(err)?;
        result.insert(qualify(&unit.path,&id),format!("{:x}",Sha256::digest(bytes)));
    }
    Ok(Some(result))
}
fn save_function_receipts(tx:&rusqlite::Transaction<'_>,uid:i64,receipts:&std::collections::BTreeMap<String,String>)->Result<()>{
    for (key,digest) in receipts{
        tx.execute("INSERT INTO function_fact_receipts_v1(unit_id,key,fact_sha256) VALUES(?1,?2,?3)",params![uid,key,digest]).map_err(err)?;
    }
    Ok(())
}
/// Try a granular update within the existing unit. None means fall back to
/// full replacement (legacy/partial data, changed producer or missing receipt).
fn retain_function_rows(tx:&rusqlite::Transaction<'_>,p:&PreparedUnit,generation:i64)->Result<Option<usize>>{
    use std::collections::{BTreeMap,BTreeSet};
    let unit=&p.unit;
    let digest=fact_receipt(unit)?;
    let Some(new)=function_receipts(unit)? else{return Ok(None)};
    let uid:Option<i64>=tx.query_row(
        "SELECT u.id FROM units u JOIN unit_fact_receipts r ON r.unit_id=u.id WHERE u.path=?1 AND u.compiler=?2 AND u.compiler_version=?3 AND u.compiler_git_sha IS ?4 AND u.schema=?5 AND u.outcome='accepted' AND u.diagnostic IS NULL",
        params![unit.path,unit.compiler,unit.compiler_version,unit.compiler_git_sha,crate::facts::SCHEMA],|r|r.get(0)).optional().map_err(err)?;
    let Some(uid)=uid else{return Ok(None)};
    let old:BTreeMap<String,String>={
        let mut st=tx.prepare("SELECT key,fact_sha256 FROM function_fact_receipts_v1 WHERE unit_id=?1").map_err(err)?;
        let rows=st.query_map([uid],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    let keys:BTreeSet<String>={
        let mut st=tx.prepare("SELECT key FROM functions WHERE unit_id=?1").map_err(err)?;
        let rows=st.query_map([uid],|r|r.get(0)).map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    if old.is_empty() || !old.keys().eq(keys.iter()){return Ok(None);}
    let changed:BTreeSet<String>=old.keys().chain(new.keys()).filter(|k|old.get(*k)!=new.get(*k)).cloned().collect();
    // Remove all changed owners before inserting any, so a moved binding or
    // site key cannot collide with its former owner. Constant table names.
    for key in &changed{
        tx.execute("DELETE FROM vectors WHERE unit_id=?1 AND key=?2",params![uid,key]).map_err(err)?;
        for table in ["bindings","refs","field_refs","calls","flows","guards","sites","site_keys"]{
            tx.execute(&format!("DELETE FROM {table} WHERE unit_id=?1 AND fn=?2"),params![uid,key]).map_err(err)?;
        }
        tx.execute("DELETE FROM functions WHERE unit_id=?1 AND key=?2",params![uid,key]).map_err(err)?;
        tx.execute("DELETE FROM function_fact_receipts_v1 WHERE unit_id=?1 AND key=?2",params![uid,key]).map_err(err)?;
    }
    let mut delta=unit.clone();
    delta.records.retain(|v|{
        let owner=if st(v,"kind")=="function"{st(v,"id")}else{st(v,"fn")};
        changed.contains(&qualify(&unit.path,owner))
    });
    let rows=insert_records(tx,&delta,uid,generation)?;
    for key in &changed{
        if let Some(digest)=new.get(key){
            tx.execute("INSERT INTO function_fact_receipts_v1(unit_id,key,fact_sha256) VALUES(?1,?2,?3)",params![uid,key,digest]).map_err(err)?;
        }
    }
    tx.execute("UPDATE units SET sha256=?2,size=?3,mtime_ns=?4,lines=?5,source=?6,generation=?7 WHERE id=?1",
        params![uid,unit.sha256,p.size,p.mtime_ns,unit.lines,p.source,generation]).map_err(err)?;
    tx.execute("UPDATE unit_fact_receipts SET fact_sha256=?2 WHERE unit_id=?1",params![uid,digest]).map_err(err)?;
    save_dependencies(tx,uid,unit)?;
    // Retained embeddings keep their signature but must follow the new source pin.
    tx.execute("UPDATE vectors SET source_sha256=?2,generation=?3 WHERE unit_id=?1",
        params![uid,unit.sha256,generation]).map_err(err)?;
    tx.execute("DELETE FROM unit_local_fact_bundles WHERE unit_id=?1",[uid]).map_err(err)?;
    retain_local_bundle(tx,uid,unit)?;
    // Reconcile against all members, including removed declarations and unchanged callers.
    let diagnostics = crate::diagnostics::ingest(tx, uid, unit, Some(&p.source), &digest)?;
    crate::code_map::index_unit(tx,uid,&unit.path,Some(&p.source))?;
    crate::signals::index_unit(tx,uid,&unit.path,Some(&p.source))?;
    Ok(Some(rows + diagnostics))
}

fn insert_unit(
    tx: &rusqlite::Transaction<'_>,
    unit: &Unit,
    source: Option<&str>,
    size: i64,
    mtime_ns: i64,
    generation: i64,
) -> Result<usize> {
    let u = unit.path.as_str();
    // Preserve the parent and its diagnostic edges only on accepted-to-accepted
    // refresh. All other projections still require full unit invalidation.
    let keep: Option<i64> = if unit.outcome == "accepted"
        && unit.records.iter().any(|r| r.get("diagnostic_index_v1").is_some())
    {
        tx.query_row("SELECT id FROM units WHERE path=?1 AND outcome='accepted'",
            [u], |r| r.get(0)).optional().map_err(err)?
    } else { None };
    if let Some(uid) = keep {
        tx.execute("DELETE FROM diagnostic_exports WHERE unit_id=?1", [uid]).map_err(err)?;
        for table in UNIT_PROJECTIONS {
            tx.prepare_cached(&format!("DELETE FROM {table} WHERE unit_id=?1"))
                .map_err(err)?.execute([uid]).map_err(err)?;
        }
    } else {
        tx.execute("DELETE FROM units WHERE path=?1", params![u]).map_err(err)?;
    }
    let uid: i64 = tx.query_row(
        "INSERT INTO units(path,sha256,size,mtime_ns,compiler,compiler_version,compiler_git_sha,schema,outcome,diagnostic,lines,source,generation)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT(path) DO UPDATE SET sha256=excluded.sha256,size=excluded.size,
         mtime_ns=excluded.mtime_ns,compiler=excluded.compiler,compiler_version=excluded.compiler_version,
         compiler_git_sha=excluded.compiler_git_sha,schema=excluded.schema,outcome=excluded.outcome,
         diagnostic=excluded.diagnostic,lines=excluded.lines,source=excluded.source,generation=excluded.generation
         RETURNING id",
        params![u, unit.sha256, size, mtime_ns, unit.compiler, unit.compiler_version, unit.compiler_git_sha,
            crate::facts::SCHEMA, unit.outcome, unit.diagnostic.as_ref().map(|d| d.to_string()), unit.lines,
            source, generation], |r| r.get(0)).map_err(err)?;
    let receipt = fact_receipt(unit)?;
    tx.execute(
        "INSERT INTO unit_fact_receipts(unit_id,fact_sha256) VALUES(?1,?2)
         ON CONFLICT(unit_id) DO UPDATE SET fact_sha256=excluded.fact_sha256",
        params![uid, receipt],
    )
    .map_err(err)?;
    save_dependencies(tx, uid, unit)?;
    retain_local_bundle(tx, uid, unit)?;
    let diagnostics = crate::diagnostics::ingest(tx, uid, unit, source, &receipt)?;
    if let Some(receipts)=function_receipts(unit)?{save_function_receipts(tx,uid,&receipts)?;}
    let rows=insert_records(tx,unit,uid,generation)?;
    crate::code_map::index_unit(tx,uid,u,source)?;
    crate::signals::index_unit(tx,uid,u,source)?;
    Ok(diagnostics + rows)
}
fn insert_records(tx:&rusqlite::Transaction<'_>,unit:&Unit,uid:i64,generation:i64)->Result<usize>{
    let u=unit.path.as_str();
    let mut rows = 0usize;
    {
        let mut f_ins = tx.prepare("INSERT INTO functions(unit_id,key,qname,arity,owner,ret,suspends,line,col,end_line,coverage,gaps,rejected) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)").map_err(err)?;
        let mut b_ins = tx.prepare("INSERT INTO bindings(unit_id,key,fn,name,type,mutable,role,param_index,line,col) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)").map_err(err)?;
        let mut r_ins = tx.prepare("INSERT INTO refs(unit_id,binding,fn,access,line,col,guard) VALUES(?1,?2,?3,?4,?5,?6,?7)").map_err(err)?;
        let mut fr_ins = tx.prepare("INSERT INTO field_refs(unit_id,field,fn,access,line,col,guard) VALUES(?1,?2,?3,?4,?5,?6,?7)").map_err(err)?;
        let mut c_ins = tx.prepare("INSERT INTO calls(unit_id,fn,callee,call_kind,certainty,line,col,guard,args) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)").map_err(err)?;
        let mut fl_ins = tx.prepare("INSERT INTO flows(unit_id,fn,dst,src,rel,line,col,guard) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)").map_err(err)?;
        let mut g_ins = tx.prepare("INSERT INTO guards(unit_id,key,fn,parent,form,arm,line,col,text,reads,negates) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)").map_err(err)?;
        let mut s_ins = tx
            .prepare("INSERT INTO sites(unit_id,fn,line,col,guard) VALUES(?1,?2,?3,?4,?5)")
            .map_err(err)?;
        let mut sk_ins = tx
            .prepare(
                "INSERT INTO site_keys(unit_id,key,fn,line,col,guard) VALUES(?1,?2,?3,?4,?5,?6)",
            )
            .map_err(err)?;
        let mut function_embeddings: Vec<(String, String, String, String, i64)> = Vec::new();
        for v in &unit.records {
            let fnk = q_opt(u, v, "fn");
            let (line, col) = (int(v, "line"), int(v, "col"));
            let guard = q_opt(u, v, "guard");
            match st(v, "kind") {
                "function" => {
                    function_embeddings.push((
                        qualify(u, st(v, "id")),
                        st(v, "qname").to_string(),
                        st(v, "owner").to_string(),
                        st(v, "ret").to_string(),
                        int(v, "arity"),
                    ));
                    f_ins
                        .execute(params![
                            uid,
                            qualify(u, st(v, "id")),
                            st(v, "qname"),
                            int(v, "arity"),
                            st(v, "owner"),
                            st(v, "ret"),
                            v.get("suspends").and_then(Value::as_bool).unwrap_or(false),
                            line,
                            col,
                            int(v, "end_line"),
                            st(v, "coverage"),
                            v.get("gaps").cloned().unwrap_or(Value::Null).to_string(),
                            v.get("rejected")
                                .filter(|r| !r.is_null())
                                .map(|r| r.to_string())
                        ])
                        .map_err(err)?;
                }
                "binding" => {
                    let key = qualify(u, st(v, "id"));
                    let pi = v.get("param_index").and_then(Value::as_i64);
                    b_ins
                        .execute(params![
                            uid,
                            key,
                            fnk,
                            st(v, "name"),
                            st(v, "type"),
                            v.get("mutable").and_then(Value::as_bool).unwrap_or(false),
                            st(v, "role"),
                            pi,
                            line,
                            col
                        ])
                        .map_err(err)?;
                    if let (Some(i), Some(f)) = (pi, &fnk) {
                        fl_ins
                            .execute(params![
                                uid,
                                f,
                                key,
                                format!("{f}#param{i}"),
                                "BINDS_PARAM",
                                line,
                                col,
                                Option::<String>::None
                            ])
                            .map_err(err)?;
                        rows += 1;
                    }
                }
                "ref" => {
                    r_ins
                        .execute(params![
                            uid,
                            qualify(u, st(v, "binding")),
                            fnk,
                            st(v, "access"),
                            line,
                            col,
                            guard
                        ])
                        .map_err(err)?;
                }
                "field_ref" => {
                    fr_ins
                        .execute(params![
                            uid,
                            qualify(u, st(v, "field")),
                            fnk,
                            st(v, "access"),
                            line,
                            col,
                            guard
                        ])
                        .map_err(err)?;
                }
                "call" => {
                    let args: Vec<Value> = v
                        .get("args")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .map(|arg| {
                                    let mut o = arg.clone();
                                    if let Some(m) = o.as_object_mut() {
                                        let r = qualify_list(u, arg, "reads");
                                        m.insert(
                                            "reads".into(),
                                            serde_json::from_str(&r).unwrap_or(Value::Null),
                                        );
                                    }
                                    o
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    c_ins
                        .execute(params![
                            uid,
                            fnk,
                            qualify(u, st(v, "callee")),
                            st(v, "call_kind"),
                            st(v, "certainty"),
                            line,
                            col,
                            guard,
                            Value::Array(args).to_string()
                        ])
                        .map_err(err)?;
                }
                "flow" => {
                    fl_ins
                        .execute(params![
                            uid,
                            fnk,
                            qualify(u, st(v, "dst")),
                            qualify(u, st(v, "src")),
                            st(v, "rel"),
                            line,
                            col,
                            guard
                        ])
                        .map_err(err)?;
                }
                "guard" => {
                    g_ins
                        .execute(params![
                            uid,
                            qualify(u, st(v, "id")),
                            fnk,
                            q_opt(u, v, "parent"),
                            st(v, "form"),
                            int(v, "arm"),
                            line,
                            col,
                            st(v, "text"),
                            qualify_list(u, v, "reads"),
                            qualify_list(u, v, "negates")
                        ])
                        .map_err(err)?;
                }
                "site" => {
                    s_ins
                        .execute(params![uid, fnk, line, col, guard])
                        .map_err(err)?;
                    if let Some(key) = v.get("id").and_then(Value::as_str) {
                        sk_ins
                            .execute(params![uid, qualify(u, key), fnk, line, col, guard])
                            .map_err(err)?;
                        rows += 1;
                    }
                }
                other => return Err(format!("unreachable record kind {other}")),
            }
            rows += 1;
        }
        // Derived similarity index, in the same transaction as the facts.
        for (key, qname, owner, ret, arity) in &function_embeddings {
            crate::vector::upsert_function_embedding(
                tx,
                uid,
                key,
                qname,
                owner,
                ret,
                *arity,
                &unit.sha256,
                generation,
            )?;
        }
    }
    Ok(rows)
}

/// Parse and ingest one facts file.
pub fn ingest_file(
    store: &mut Store,
    facts: &std::path::Path,
    source: Option<&str>,
    size: i64,
    mtime_ns: i64,
) -> Result<IngestStats> {
    let text = crate::update::read_text_bounded(facts, crate::update::FACTS_LIMIT)
        .map_err(|e| format!("{}: {e}", facts.display()))?;
    let unit = crate::facts::parse(&text)?;
    replace_unit(store, &unit, source, size, mtime_ns)
}

#[cfg(test)]
mod local_bundle_tests {
    use super::*;
    fn fixture(path: &str, source: &str, outcome: &str) -> Unit {
        let header = serde_json::json!({"kind":"unit","schema":crate::facts::SCHEMA,
            "unit":path,"source_sha256":crate::update::hex_sha256(source.as_bytes()),
            "compiler":"fixture","compiler_version":"1","outcome":outcome,"lines":1});
        crate::facts::parse(&format!("{}\n", header)).unwrap()
    }
    fn payload(store: &Store, path: &str) -> Option<(String, Vec<u8>)> {
        store.conn.query_row(
            "SELECT b.payload_sha256,b.payload FROM unit_local_fact_bundles b JOIN units u ON u.id=b.unit_id WHERE u.path=?1",
            [path],|r|Ok((r.get(0)?,r.get(1)?))).optional().unwrap()
    }
    #[test]
    fn retain_backfill_replace_remove_and_reject() {
        let mut store = Store::open_memory().unwrap();
        let a = fixture("a.atto", "private-source-fixture", "accepted");
        let first = replace_unit(&mut store, &a, Some("private-source-fixture"), 22, 0).unwrap();
        let (hash, bytes) = payload(&store, "a.atto").unwrap();
        assert_eq!(hash, format!("{:x}", Sha256::digest(&bytes)));
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(!text.contains("private-source-fixture"));
        assert_eq!(crate::facts::parse(text).unwrap().sha256, a.sha256);
        store
            .conn
            .execute("DELETE FROM unit_local_fact_bundles", [])
            .unwrap();
        let retry = replace_unit(&mut store, &a, Some("private-source-fixture"), 22, 0).unwrap();
        assert_eq!(first.generation, retry.generation);
        assert_eq!(payload(&store, "a.atto").unwrap(), (hash, bytes));
        let b = fixture("a.atto", "next", "rejected");
        replace_unit(&mut store, &b, Some("next"), 4, 0).unwrap();
        assert!(payload(&store, "a.atto").is_none());
        let c = fixture("a.atto", "third", "accepted");
        replace_unit(&mut store, &c, Some("third"), 5, 0).unwrap();
        assert!(payload(&store, "a.atto").is_some());
        store.remove_units(&["a.atto".to_owned()]).unwrap();
        assert_eq!(
            store
                .conn
                .query_row("SELECT count(*) FROM unit_local_fact_bundles", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn refresh_rollback_preserves_payload() {
        let mut store = Store::open_memory().unwrap();
        let a = fixture("a.atto", "old", "accepted");
        replace_unit(&mut store, &a, Some("old"), 3, 0).unwrap();
        let before = payload(&store, "a.atto").unwrap();
        let base = store.generation().unwrap();
        let p = PreparedUnit {
            unit: fixture("a.atto", "new", "accepted"),
            source: "new".into(),
            size: 3,
            mtime_ns: 0,
        };
        assert!(apply_refresh(&mut store, base, &[p], &["missing.atto".into()]).is_err());
        assert_eq!(store.generation().unwrap(), base);
        assert_eq!(payload(&store, "a.atto").unwrap(), before);
    }
    #[test]
    fn retained_bundle_corruption_is_not_a_semantic_noop(){
        let mut s=Store::open_memory().unwrap();
        let a=fixture("a.atto","old","accepted");
        replace_unit(&mut s,&a,Some("old"),3,0).unwrap();
        let base=s.generation().unwrap();
        let (hash,bytes)=payload(&s,"a.atto").unwrap();
        let mut variants=vec![(hash.clone(),b"{}\n".to_vec())];
        for bad in [
            fixture("b.atto","old","accepted"),
            fixture("a.atto","new","accepted"),
        ] {
            let b=local_bundle(&bad).unwrap().unwrap();
            variants.push((format!("{:x}",Sha256::digest(&b)),b));
        }
        let mut bad=a.clone();bad.compiler_version="different".into();
        let b=local_bundle(&bad).unwrap().unwrap();
        variants.push((format!("{:x}",Sha256::digest(&b)),b));
        let mut bad=a.clone();bad.lines+=1;
        let b=local_bundle(&bad).unwrap().unwrap();
        variants.push((format!("{:x}",Sha256::digest(&b)),b));
        let b=[b" ".as_slice(),bytes.as_slice()].concat();
        variants.push((format!("{:x}",Sha256::digest(&b)),b));
        for (digest,b) in variants {
            s.conn.execute("UPDATE unit_local_fact_bundles SET payload_sha256=?1,payload=?2",params![digest,b]).unwrap();
            let corrupt=payload(&s,"a.atto").unwrap();
            assert!(replace_unit(&mut s,&a,Some("old"),3,0).is_err());
            assert_eq!(s.generation().unwrap(),base);
            assert_eq!(payload(&s,"a.atto").unwrap(),corrupt);
            let p=PreparedUnit{unit:a.clone(),source:"old".into(),size:3,mtime_ns:0};
            assert!(apply_refresh(&mut s,base,&[p],&[]).is_err());
            assert_eq!(s.generation().unwrap(),base);
            assert_eq!(payload(&s,"a.atto").unwrap(),corrupt);
        }
        s.conn.execute("UPDATE unit_local_fact_bundles SET payload_sha256=?1,payload=?2",params![hash,bytes]).unwrap();
        assert_eq!(replace_unit(&mut s,&a,Some("old"),3,0).unwrap().generation,base);
    }

    #[test]
    fn pinned_bundle_read_rejects_stale_and_rehashed_payload(){
        let mut s=Store::open_memory().unwrap();
        let a=fixture("a.atto","old","accepted");
        let generation=replace_unit(&mut s,&a,Some("old"),3,0).unwrap().generation;
        let facts=fact_receipt(&a).unwrap();
        let (hash,bytes)=payload(&s,"a.atto").unwrap();
        assert_eq!(read_local_bundle(&s,&a.path,generation,&a.sha256,&facts).unwrap().unwrap(),LocalBundle{payload_sha256:hash.clone(),payload:bytes.clone()});
        assert!(read_local_bundle(&s,&a.path,generation+1,&a.sha256,&facts).is_err());
        assert!(read_local_bundle(&s,&a.path,generation,&"0".repeat(64),&facts).is_err());
        assert!(read_local_bundle(&s,&a.path,generation,&a.sha256,&"0".repeat(64)).is_err());
        let mut wrong=a.clone();wrong.lines+=1;
        let altered=local_bundle(&wrong).unwrap().unwrap();
        let digest=format!("{:x}",Sha256::digest(&altered));
        s.conn.execute("UPDATE unit_local_fact_bundles SET payload_sha256=?1,payload=?2",params![digest,altered]).unwrap();
        assert!(read_local_bundle(&s,&a.path,generation,&a.sha256,&facts).is_err());
        s.conn.execute("DELETE FROM unit_local_fact_bundles",[]).unwrap();
        assert!(read_local_bundle(&s,&a.path,generation,&a.sha256,&facts).unwrap().is_none());
        assert_eq!(s.generation().unwrap(),generation);
    }

}


#[cfg(test)]
mod canonical_refresh_generation_regressions {
    use super::*;

    #[test]
    fn refresh_rejects_noncanonical_generation_even_when_numeric_value_matches() {
        let mut store = Store::open_memory().unwrap();
        for (raw, expected) in [("01", 1), ("+1", 1), ("-0", 0), ("-1", -1)] {
            store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [raw]).unwrap();
            assert!(apply_refresh(&mut store, expected, &[], &[]).is_err(), "{raw}");
            let persisted: String = store.conn.query_row(
                "SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)
            ).unwrap();
            assert_eq!(persisted, raw);
        }
        store.conn.execute("UPDATE meta SET value='1' WHERE key='generation'", []).unwrap();
        assert_eq!(apply_refresh(&mut store, 1, &[], &[]).unwrap(), (0, 0, 1));
        assert!(apply_refresh(&mut store, 0, &[], &[]).is_err());
    }
}


#[cfg(test)]
mod generation_exhaustion_noop_regressions {
    use super::*;

    #[test]
    fn maximum_generation_allows_only_unchanged_refreshes() {
        let mut store = Store::open_memory().unwrap();
        store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [i64::MAX.to_string()]).unwrap();
        assert_eq!(apply_refresh(&mut store, i64::MAX, &[], &[]).unwrap(), (0, 0, i64::MAX));
        assert!(apply_refresh(&mut store, i64::MAX - 1, &[], &[]).is_err());
        assert!(apply_refresh_with_identity(&mut store, i64::MAX, &[], &[], Some("new")).is_err());
        let count: i64 = store.conn.query_row("SELECT COUNT(*) FROM meta WHERE key='refresh_identity_v1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
        assert_eq!(store.generation().unwrap(), i64::MAX);
    }

    #[test]
    fn identical_facts_at_maximum_succeed_but_deletion_rolls_back() {
        let mut store = Store::open_memory().unwrap();
        let unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        replace_unit(&mut store, &unit, None, 0, 0).unwrap();
        store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [i64::MAX.to_string()]).unwrap();
        let before = store.unit_inventory().unwrap();
        let result = replace_unit(&mut store, &unit, None, 0, 0).unwrap();
        assert_eq!(result.rows, 0);
        assert_eq!(result.generation, i64::MAX);
        assert!(apply_refresh(&mut store, i64::MAX, &[], &[unit.path.clone()]).is_err());
        assert_eq!(store.unit_inventory().unwrap(), before);
        assert_eq!(store.generation().unwrap(), i64::MAX);
    }
}
