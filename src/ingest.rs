//! Replace one unit's facts atomically.
//!
//! Local keys emitted by a compiler (`process/1#payable@0`, `process/1/g0`,
//! `field:Counter.total`) are qualified with the unit path
//! (`src/pay.atto::process/1#payable@0`). `builtin:` keys are global.
//! Parameter bindings additionally get a `BINDS_PARAM` flow from the callee's
//! `#paramN` port, which is what callers' `PASSED_AS` edges point at; that is
//! the join that makes value lineage interprocedural.

use rusqlite::{params,OptionalExtension};
use sha2::{Digest,Sha256};
use serde_json::Value;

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

// Canonical multiset digest: record ordering is irrelevant, multiplicity is not.
// This is an integrity receipt, not a compiler proof.
fn fact_receipt(unit:&Unit)->Result<String>{
    crate::facts::validate_source_identity(unit)?;
    // The currently supported profile is closed-unit. Qualified external
    // keys are not safe until manifests and reverse invalidation are wired.
    fn local(v:&Value)->Result<()> {
        if let Some(s)=v.as_str(){if s.contains("::"){return Err("qualified key requires linked dependency manifest".into());}}
        else if let Some(a)=v.as_array(){for item in a{local(item)?;}}
        Ok(())
    }
    for record in &unit.records{
        for field in ["id","fn","binding","field","callee","src","dst","guard","parent","reads","negates"]{
            if let Some(v)=record.get(field){local(v)?;}
        }
        if let Some(args)=record.get("args").and_then(Value::as_array){for arg in args{if let Some(v)=arg.get("reads"){local(v)?;}}}
    }
    let mut records=unit.records.iter().map(serde_json::to_string).collect::<serde_json::Result<Vec<_>>>().map_err(err)?;
    records.sort();
    let bytes=serde_json::to_vec(&serde_json::json!([unit.outcome,unit.diagnostic,unit.lines,records])).map_err(err)?;
    Ok(format!("{:x}",Sha256::digest(bytes)))
}
fn same_facts(tx:&rusqlite::Transaction<'_>,unit:&Unit,source:Option<&str>)->Result<bool>{
    if let Some(source)=source{
        if crate::update::hex_sha256(source.as_bytes())!=unit.sha256{return Err("ingest source hash mismatch".into());}
    }
    let prior:Option<(String,Option<String>)>=tx.query_row(
        "SELECT r.fact_sha256,u.source FROM units u JOIN unit_fact_receipts r ON r.unit_id=u.id WHERE u.path=?1 AND u.sha256=?2 AND u.compiler=?3 AND u.compiler_version=?4 AND u.compiler_git_sha IS ?5 AND u.schema=?6",
        params![unit.path,unit.sha256,unit.compiler,unit.compiler_version,unit.compiler_git_sha,crate::facts::SCHEMA],
        |r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    if let Some((digest,old_source))=prior{
        if digest!=fact_receipt(unit)?{return Err("same source/compiler identity supplied divergent semantic facts".into());}
        return Ok(old_source.as_deref()==source);
    }
    Ok(false)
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
    let generation = next_generation(&tx, base)?;
    if same_facts(&tx,unit,source)?{
        tx.commit().map_err(err)?;
        return Ok(IngestStats{path:unit.path.clone(),rows:0,generation:base});
    }
    let rows = insert_unit(&tx, unit, source, size, mtime_ns, generation)?;
    tx.execute("DELETE FROM meta WHERE key='refresh_identity_v1'",[]).map_err(err)?;
    tx.execute(
        "UPDATE meta SET value=?1 WHERE key='generation'",
        params![generation.to_string()],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(IngestStats {
        path: unit.path.clone(),
        rows,
        generation,
    })
}

fn next_generation(tx: &rusqlite::Transaction<'_>, base: i64) -> Result<i64> {
    let g: String = tx
        .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    if g.parse::<i64>().map_err(err)? != base {
        return Err("index changed during refresh; retry".into());
    }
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
    apply_refresh_with_identity(store,base,units,removed,None)
}
pub fn apply_refresh_with_identity(store:&mut Store,base:i64,units:&[PreparedUnit],removed:&[String],identity:Option<&str>)->Result<(usize,usize,i64)>{
    let tx=store.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let result=apply_refresh_in_tx(&tx,base,units,removed,identity)?;
    tx.commit().map_err(err)?;
    Ok(result)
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
    let generation = next_generation(tx, base)?;
    let existing:Option<String>=tx.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'",[],|r|r.get(0)).optional().map_err(err)?;
    let identity_changed=identity.is_some() && existing.as_deref()!=identity;
    if seen.is_empty() && !identity_changed {return Ok((0,0,base));}
    if identity_changed {
        let mut stmt=tx.prepare("SELECT path FROM units").map_err(err)?;
        let rows=stmt.query_map([],|r|r.get::<_,String>(0)).map_err(err)?;
        for path in rows{if !seen.contains(path.map_err(err)?.as_str()){return Err("compiler identity change must replace or remove every existing unit".into());}}
    }
    let mut rows = 0usize;
    let mut changed=identity_changed;
    for p in units {
        if !identity_changed && same_facts(tx,&p.unit,Some(&p.source))?{continue;}
        changed=true;
        if identity.is_some() && !identity_changed {
            if let Some(n)=retain_function_rows(tx,p,generation)?{rows+=n;continue;}
        }
        rows += insert_unit(
            tx,
            &p.unit,
            Some(&p.source),
            p.size,
            p.mtime_ns,
            generation,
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
        changed=true;
    }
    if !changed {return Ok((0,0,base));}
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
    let rows=insert_records(tx,&delta,uid)?;
    for key in &changed{
        if let Some(digest)=new.get(key){
            tx.execute("INSERT INTO function_fact_receipts_v1(unit_id,key,fact_sha256) VALUES(?1,?2,?3)",params![uid,key,digest]).map_err(err)?;
        }
    }
    tx.execute("UPDATE units SET sha256=?2,size=?3,mtime_ns=?4,lines=?5,source=?6,generation=?7 WHERE id=?1",
        params![uid,unit.sha256,p.size,p.mtime_ns,unit.lines,p.source,generation]).map_err(err)?;
    tx.execute("UPDATE unit_fact_receipts SET fact_sha256=?2 WHERE unit_id=?1",params![uid,digest]).map_err(err)?;
    Ok(Some(rows))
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
    tx.execute("DELETE FROM units WHERE path=?1", params![u])
        .map_err(err)?;
    tx.execute(
        "INSERT INTO units(path,sha256,size,mtime_ns,compiler,compiler_version,compiler_git_sha,schema,outcome,diagnostic,lines,source,generation)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        params![u, unit.sha256, size, mtime_ns, unit.compiler, unit.compiler_version, unit.compiler_git_sha,
            crate::facts::SCHEMA, unit.outcome, unit.diagnostic.as_ref().map(|d| d.to_string()), unit.lines,
            source, generation]).map_err(err)?;
    let uid = tx.last_insert_rowid();
    tx.execute("INSERT INTO unit_fact_receipts(unit_id,fact_sha256) VALUES(?1,?2)",params![uid,fact_receipt(unit)?]).map_err(err)?;
    if let Some(receipts)=function_receipts(unit)?{save_function_receipts(tx,uid,&receipts)?;}
    insert_records(tx,unit,uid)
}
fn insert_records(tx:&rusqlite::Transaction<'_>,unit:&Unit,uid:i64)->Result<usize>{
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
        for v in &unit.records {
            let fnk = q_opt(u, v, "fn");
            let (line, col) = (int(v, "line"), int(v, "col"));
            let guard = q_opt(u, v, "guard");
            match st(v, "kind") {
                "function" => {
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
    let text = std::fs::read_to_string(facts).map_err(|e| format!("{}: {e}", facts.display()))?;
    let unit = crate::facts::parse(&text)?;
    replace_unit(store, &unit, source, size, mtime_ns)
}
