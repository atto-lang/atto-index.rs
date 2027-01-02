//! Typed correlation with the versioned AttoCoverage runtime store.
//! No SQL or filename is accepted from a query caller.
use crate::{err, store::Store, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn hash(v: &Value) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).map_err(err)?)
    ))
}

pub(crate) fn manifest_bytes(db: &Connection) -> Result<Vec<u8>> {
    let mut q=db.prepare("SELECT path,sha256,compiler,compiler_version,compiler_git_sha,schema,outcome FROM units ORDER BY path COLLATE BINARY LIMIT 100001").map_err(err)?;
    let rows = crate::query::collect_bounded(&mut q, [], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
    if rows.is_empty() {
        return Err("empty or oversized static manifest".into());
    }
    let mut units = Vec::new();
    for (path, sha, compiler, version, git, schema, outcome) in rows {
        if !hex64(&sha) || outcome != "accepted" || schema != "atto-index-facts-v1" {
            return Err("invalid or rejected static unit; coverage binding unavailable".into());
        }
        units.push((
            path,
            hash(&json!([sha, compiler, version, git, schema, outcome]))?,
        ));
    }
    serde_json::to_vec(&json!({"config":"atto-index-facts-v1","units":units})).map_err(err)
}

pub(crate) fn manifest(db: &Connection) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(manifest_bytes(db)?)))
}
pub fn manifest_report(store: &Store) -> Result<Value> {
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    let digest = manifest(&tx)?;
    tx.commit().map_err(err)?;
    Ok(
        json!({"static_manifest_sha256":digest,"profile":"atto-index-facts-v1","scope":"declared unit identities; compiler configuration and source authenticity not independently established"}),
    )
}
fn check_runtime(db: &Connection) -> Result<()> {
    let v: u32 = db
        .query_row(
            "SELECT version FROM runtime.cov_schema WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if v != 1 {
        return Err("unsupported runtime coverage schema".into());
    }
    Ok(())
}
pub fn maps(store: &Store, after: &str, limit: u32) -> Result<Value> {
    if (!after.is_empty() && !hex64(after)) || !(1..=100).contains(&limit) {
        return Err("invalid map pagination".into());
    }
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    check_runtime(&tx)?;
    let digest = manifest(&tx)?;
    let mut rows = {
        let mut q=tx.prepare("SELECT map_id,backend,target,source_tree,static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id>?1 ORDER BY map_id LIMIT ?2").map_err(err)?;
        let v=crate::query::collect_bounded(&mut q, params![after,limit+1],|r|Ok(json!({"map_id":r.get::<_,String>(0)?,"backend":r.get::<_,String>(1)?,"target":r.get::<_,String>(2)?,"source_tree":r.get::<_,String>(3)?,"matches_manifest":r.get::<_,Option<String>>(4)?.as_deref()==Some(digest.as_str())})))?;
        v
    };
    let truncated = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = rows
        .last()
        .and_then(|r| r["map_id"].as_str())
        .map(str::to_owned);
    tx.commit().map_err(err)?;
    Ok(json!({"maps":rows,"truncated":truncated,"next_after":next}))
}
pub fn gaps(store: &Store, map: &str, after: i64, limit: u32) -> Result<Value> {
    site_report(store, map, after, limit, true)
}
/// Inspect every declared site, not just uncovered/unasserted sites.
pub fn links(store: &Store, map: &str, after: i64, limit: u32) -> Result<Value> {
    site_report(store, map, after, limit, false)
}
fn site_report(store: &Store, map: &str, after: i64, limit: u32, only_gaps: bool) -> Result<Value> {
    if !hex64(map) || after < -1 || !(1..=100).contains(&limit) {
        return Err("invalid coverage pagination".into());
    }
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    check_runtime(&tx)?;
    let digest = manifest(&tx)?;
    let binding: Option<String> = {
        let mut q = tx.prepare("SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1").map_err(err)?;
        let mut bindings = crate::query::collect_bounded(&mut q, [map], |r| r.get::<_, Option<String>>(0))?;
        if bindings.len() != 1 {
            return Err("missing or ambiguous static manifest binding".into());
        }
        bindings.pop().flatten()
    };
    if binding.as_deref() != Some(digest.as_str()) {
        return Err("missing or stale static manifest binding".into());
    }
    let mut rows = {
        let mut q=tx.prepare("SELECT s.ordinal,s.semantic_id,s.kind,s.symbol,s.file,s.line,s.column_no,s.covered,EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 a WHERE a.map_id=s.map_id AND a.ordinal=s.ordinal) FROM runtime.cov_index_sites_v1 s WHERE s.map_id=?1 AND s.ordinal>?2 AND (?4=0 OR s.covered=0 OR (s.kind IN ('error','cleanup','ownership','cancellation','actor','resource') AND NOT EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 a WHERE a.map_id=s.map_id AND a.ordinal=s.ordinal))) ORDER BY s.ordinal LIMIT ?3").map_err(err)?;
        let v = crate::query::collect_bounded(&mut q, params![map, after, limit + 1, only_gaps], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, bool>(7)?,
                    r.get::<_, bool>(8)?,
                ))
            })?;
        v
    };
    let truncated = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = rows.last().map(|r| r.0);
    let mut gaps = Vec::new();
    for (ordinal, id, kind, symbol, file, line, col, covered, asserted) in rows {
        // Require explicit compiler-issued key plus independent unit/start-position consistency; never guess from positions.
        let mut q=tx.prepare(include_str!("coverage_site_candidates.sql")).map_err(err)?;
        let candidates=crate::query::collect_bounded(&mut q, params![&id,&file,line,col,&kind],|r|Ok(json!({"kind":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"unit":r.get::<_,String>(2)?})))?;
        // Broad lookup is diagnostic only; it can never authorize a match.
        let (mapping, reason) = match candidates.as_slice() {
            [] => {
                let mut diagnostic=tx.prepare(include_str!("coverage_site_diagnostics.sql")).map_err(err)?;
                let has_exact=diagnostic.exists(params![&id,&file,line,col]).map_err(err)?;
                if has_exact { ("unmapped", "incompatible_static_kind_or_owner") }
                else { ("unmapped", "no_exact_key_unit_and_position") }
            }
            [_] => ("matched", "exact_declared_key_unit_and_position"),
            _ => ("ambiguous", "multiple_exact_candidates"),
        };
        gaps.push(json!({"ordinal":ordinal,"semantic_id":id,"kind":kind,"symbol":symbol,"file":file,"line":line,"column":col,"covered":covered,"has_eligible_assertion":asserted,"mapping":mapping,"mapping_reason":reason,"static_candidates":candidates}));
    }
    tx.commit().map_err(err)?;
    let mut result = json!({"map_id":map,"static_manifest_sha256":digest,"truncated":truncated,"next_after":next,"scope":"declared exact key/unit/position correspondence and coverage observations; not compiler completeness, semantic equivalence, or release qualification"});
    result[if only_gaps { "gaps" } else { "links" }] = json!(gaps);
    Ok(result)
}


// PR snapshots reuse the exact manifest algorithm above and capture fact
// receipts in the same SQLite read transaction. A digest binds the declared
// snapshot, not a Git tree or independently authenticated compiler output.
/// (manifest digest, receipt digest, per-unit receipts, per-unit fact digests)
pub(crate) type PrSnapshot = (String, String, std::collections::BTreeMap<String,String>, std::collections::BTreeMap<String,String>);
fn pr_snapshot_inner(store: &Store) -> Result<PrSnapshot> {
    store.with_query_budget(|| {
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        let result=pr_snapshot_read(&tx)?;
        tx.commit().map_err(err)?;
        Ok(result)
    })
}
pub(crate) fn pr_snapshot_read(tx:&Connection)->Result<PrSnapshot>{
    let digest=manifest(tx)?;
    let mut units=std::collections::BTreeMap::new();
    let mut sources=std::collections::BTreeMap::new();
    {
        let mut q=tx.prepare("SELECT u.path,u.sha256,u.compiler,u.compiler_version,u.compiler_git_sha,u.schema,u.outcome,r.fact_sha256 FROM units u LEFT JOIN unit_fact_receipts r ON r.unit_id=u.id ORDER BY u.path COLLATE BINARY LIMIT 100001").map_err(err)?;
        let rows=crate::query::collect_bounded(&mut q, [], |r| Ok((
            r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,String>(5)?,
            r.get::<_,String>(6)?,r.get::<_,Option<String>>(7)?
        )))?;
        for (path,source,compiler,version,git,schema,outcome,facts) in rows {
            let facts=facts.filter(|f|hex64(f)).ok_or("missing or invalid unit fact receipt; re-index required")?;
            if path.is_empty() || units.len()>=100000 {return Err("invalid path or PR snapshot exceeds unit budget".into());}
            let fingerprint=hash(&json!([source,compiler,version,git,schema,outcome,facts]))?;
            sources.insert(path.clone(), source);
            if units.insert(path,fingerprint).is_some(){return Err("duplicate unit identity".into());}
        }
    }
    if units.is_empty(){return Err("empty PR snapshot".into());}
    let id=hash(&json!({"schema":"atto-pr-static-snapshot-v1","manifest":digest,"units":units}))?;
    Ok((id,digest,units,sources))
}

pub fn pr_snapshot(store:&Store)->Result<Value>{
    crate::query::with_materialization_budget(|| pr_snapshot_bounded(store))
}

fn pr_snapshot_bounded(store:&Store)->Result<Value>{
    let (id,manifest,units,sources)=pr_snapshot_inner(store)?;
    Ok(json!({"schema":"atto-pr-static-snapshot-v1","snapshot_id":id,"static_manifest_sha256":manifest,"units":units,"source_sha256_by_unit":sources,
        "scope":"declared static unit and fact receipts; source tree and producer authenticity not established"}))
}

fn classify(a:Option<&str>,b:Option<&str>,h:Option<&str>)->&'static str{
    if a==b && a==h {"unchanged"}
    else if b==h {"both_same_declared_change"}
    else if a==b {"head_only"}
    else if a==h {"base_only"}
    else {"both_changed_differently"}
}

pub fn pr_delta(ancestor:&Store,base:&Store,head:&Store,expected:[&str;3])->Result<Value>{
    crate::query::with_materialization_budget(|| pr_delta_bounded(ancestor,base,head,expected))
}

fn pr_delta_bounded(ancestor:&Store,base:&Store,head:&Store,expected:[&str;3])->Result<Value>{
    if expected.iter().any(|x|!hex64(x)){return Err("invalid expected snapshot identity".into());}
    let (a_id,a_manifest,a,_)=pr_snapshot_inner(ancestor)?;
    let (b_id,b_manifest,b,_)=pr_snapshot_inner(base)?;
    let (h_id,h_manifest,h,_)=pr_snapshot_inner(head)?;
    if [a_id.as_str(),b_id.as_str(),h_id.as_str()]!=expected{return Err("stale or mismatched PR snapshot".into());}
    let keys:std::collections::BTreeSet<_>=a.keys().chain(b.keys()).chain(h.keys()).collect();
    let mut changes=Vec::new();
    for key in keys {
        let x=a.get(key).map(String::as_str);
        let y=b.get(key).map(String::as_str);
        let z=h.get(key).map(String::as_str);
        let state=classify(x,y,z);
        if state!="unchanged"{
            changes.push(json!({"unit":key,"ancestor":x,"base":y,"head":z,"classification":state,
                "requires_overlap_review":state=="both_changed_differently"}));
        }
    }
    Ok(json!({"schema":"atto-pr-static-delta-v1","ancestor_snapshot":a_id,"base_snapshot":b_id,"head_snapshot":h_id,
        "ancestor_manifest":a_manifest,"base_manifest":b_manifest,"head_manifest":h_manifest,"changes":changes,
        "merge_eligible":false,"scope":"declared unit fingerprint comparison only; independent per-database snapshots; no symbol equivalence, Git freshness or semantic conflict proof"}))
}

#[cfg(test)]
mod pr_delta_tests {
    use super::*;
    #[test] fn all_three_way_states(){
        let values=[None,Some("a"),Some("b"),Some("c")];
        for a in values { for b in values { for h in values {
            let c=classify(a,b,h);
            assert_eq!(c=="unchanged",a==b && a==h);
            assert_eq!(c=="both_changed_differently",a!=b && a!=h && b!=h);
            assert_eq!(c=="head_only",a==b && a!=h);
            assert_eq!(c=="base_only",a==h && a!=b);
            assert_eq!(c=="both_same_declared_change",b==h && a!=b);
        }}}
    }
    #[test] fn empty_snapshot_fails(){
        assert!(pr_snapshot(&Store::open_memory().unwrap()).is_err());
    }
    #[test] fn delete_edit_overlap(){
        assert_eq!(classify(Some("old"),None,Some("edited")),"both_changed_differently");
    }
}


/// Candidate preservation of declared unit fingerprints, not semantic proof.
fn candidate_class(a:Option<&str>,b:Option<&str>,h:Option<&str>,m:Option<&str>)->(&'static str,&'static str){
    let change=classify(a,b,h);
    if change=="both_changed_differently" {return (change,"overlap_requires_review");}
    let expected=if b==a {h} else {b};
    let assessment=if m==expected {"declared_fingerprint_preserved"}
        else if change=="unchanged" {"candidate_only_change"}
        else {"expected_fingerprint_not_preserved"};
    (change,assessment)
}

/// Four independently pinned declared snapshots, not an atomic multi-DB read.
pub fn pr_candidate(ancestor:&Store,base:&Store,head:&Store,candidate:&Store,expected:[&str;4])->Result<Value>{
    crate::query::with_materialization_budget(|| pr_candidate_bounded(ancestor,base,head,candidate,expected))
}

fn pr_candidate_bounded(ancestor:&Store,base:&Store,head:&Store,candidate:&Store,expected:[&str;4])->Result<Value>{
    if expected.iter().any(|x|!hex64(x)){return Err("invalid expected snapshot identity".into());}
    let (a_id,a_manifest,a,_)=pr_snapshot_inner(ancestor)?;
    let (b_id,b_manifest,b,_)=pr_snapshot_inner(base)?;
    let (h_id,h_manifest,h,_)=pr_snapshot_inner(head)?;
    let (m_id,m_manifest,m,_)=pr_snapshot_inner(candidate)?;
    if [a_id.as_str(),b_id.as_str(),h_id.as_str(),m_id.as_str()]!=expected{
        return Err("stale or mismatched candidate snapshot".into());
    }
    let keys:std::collections::BTreeSet<_>=a.keys().chain(b.keys()).chain(h.keys()).chain(m.keys()).collect();
    let mut changes=Vec::new();
    let mut review_count=0usize;
    for key in keys {
        let x=a.get(key).map(String::as_str);
        let y=b.get(key).map(String::as_str);
        let z=h.get(key).map(String::as_str);
        let w=m.get(key).map(String::as_str);
        let (change,assessment)=candidate_class(x,y,z,w);
        if change=="unchanged" && assessment=="declared_fingerprint_preserved"{continue;}
        let review=assessment!="declared_fingerprint_preserved";
        if review{review_count+=1;}
        changes.push(json!({"unit":key,"ancestor":x,"base":y,"head":z,"candidate":w,
            "classification":change,"candidate_assessment":assessment,"requires_review":review}));
    }
    Ok(json!({"schema":"atto-pr-static-candidate-v1",
        "ancestor_snapshot":a_id,"base_snapshot":b_id,"head_snapshot":h_id,"candidate_snapshot":m_id,
        "ancestor_manifest":a_manifest,"base_manifest":b_manifest,"head_manifest":h_manifest,"candidate_manifest":m_manifest,
        "review_count":review_count,"changes":changes,"merge_eligible":false,
        "scope":"declared unit fingerprint observations only; no Git tree binding, symbol equivalence, dependency completeness, semantic verification or merge authorization"}))
}

#[cfg(test)]
mod pr_candidate_tests {
    use super::*;
    #[test] fn exhaustive_candidate_partition(){
        let values=[None,Some("a"),Some("b"),Some("c")];
        for a in values {for b in values {for h in values {for m in values {
            let (_,result)=candidate_class(a,b,h,m);
            let overlap=a!=b && a!=h && b!=h;
            assert_eq!(result=="overlap_requires_review",overlap);
            let preserves=!overlap && if a==b {m==h} else {m==b};
            assert_eq!(result=="declared_fingerprint_preserved",preserves);
            assert_eq!(result=="candidate_only_change",a==b && a==h && a!=m);
            assert_eq!(result=="expected_fingerprint_not_preserved",!overlap && !preserves && !(a==b && a==h));
            assert_eq!(candidate_class(a,b,h,m).1,candidate_class(a,h,b,m).1);
        }}}}
    }
    #[test] fn never_bless_conflict_or_candidate_only_edit(){
        assert_eq!(candidate_class(Some("a"),None,Some("b"),Some("b")).1,"overlap_requires_review");
        assert_eq!(candidate_class(None,None,None,Some("extra")).1,"candidate_only_change");
        assert_eq!(candidate_class(Some("a"),Some("a"),None,Some("a")).1,"expected_fingerprint_not_preserved");
    }
}

/// Produce a historical test-priority request using only exact declared
/// function and statement keys. Callers must independently pin the historical
/// tree, snapshot, map and full test inventory. This is never a test skip gate.
pub fn pr_affected_sites(store:&Store,request:&Value)->Result<Value>{
    crate::query::with_materialization_budget(|| pr_affected_sites_bounded(store,request))
}

fn pr_affected_sites_bounded(store:&Store,request:&Value)->Result<Value>{
    use std::collections::BTreeSet;
    let fields=["map_id","source_tree","static_manifest_sha256","snapshot_id","affected_functions","expected_tests"];
    let obj=request.as_object().ok_or("expected request object")?;
    if obj.len()!=fields.len() || fields.iter().any(|k|!obj.contains_key(*k)){
        return Err("invalid affected-sites request fields".into());
    }
    let get=|k:&str|request[k].as_str().ok_or_else(||format!("missing string {k}"));
    let map=get("map_id")?;
    let tree=get("source_tree")?;
    let expected_manifest=get("static_manifest_sha256")?;
    let snapshot=get("snapshot_id")?;
    if !hex64(map)||!hex64(expected_manifest)||!hex64(snapshot)||
       !matches!(tree.len(),40|64)||!tree.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))||
       tree.bytes().all(|b|b==b'0') {return Err("invalid pinned evidence identity".into());}
    fn ids(v:&Value,empty:bool)->Result<BTreeSet<String>>{
        let a=v.as_array().ok_or("expected identity array")?;
        if a.len()>4096||(!empty&&a.is_empty()){return Err("identity array budget or empty inventory".into());}
        let mut out=BTreeSet::new();
        for x in a{
            let s=x.as_str().ok_or("expected string identity")?;
            if s.is_empty()||s.len()>512||s.chars().any(char::is_control)||!out.insert(s.to_owned()){
                return Err("invalid or duplicate identity".into());
            }
        }
        Ok(out)
    }
    let affected=ids(&request["affected_functions"],true)?;
    let tests=ids(&request["expected_tests"],false)?;
    store.with_query_budget(|| {
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let (actual_snapshot,digest,_,_)=pr_snapshot_read(&tx)?;
        if actual_snapshot!=snapshot||digest!=expected_manifest{
            return Err("stale static snapshot or manifest".into());
        }
        let (map_tree,binding,n) = {
            let mut q=tx.prepare("SELECT source_tree,static_manifest_sha256,site_count FROM runtime.cov_index_maps_v1 WHERE map_id=?1").map_err(err)?;
            let mut rows=crate::query::collect_bounded(&mut q,[map],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,i64>(2)?)))?;
            if rows.len()!=1{return Err("missing or ambiguous coverage map".into());}
            rows.pop().ok_or("missing coverage map")?
        };
        if map_tree!=tree||binding.as_deref()!=Some(expected_manifest)||!(1..=100000).contains(&n){
            return Err("map/tree/manifest mismatch or map budget exceeded".into());
        }
        let mut unknown_functions=BTreeSet::new();
        let mut no_mapped_sites=affected.clone();
        let mut selected=BTreeSet::new();
        let mut unmapped_count=0usize;
        let mut seen_ids=BTreeSet::new();
        {
            let mut check=tx.prepare("SELECT EXISTS(SELECT 1 FROM functions WHERE key=?1)").map_err(err)?;
            for key in &affected {
                let exists:bool=check.query_row([key],|r|r.get(0)).map_err(err)?;
                if !exists {unknown_functions.insert(key.clone());}
            }
            let mut q=tx.prepare("SELECT ordinal,semantic_id,kind,file,line,column_no FROM runtime.cov_index_sites_v1 WHERE map_id=?1 ORDER BY ordinal LIMIT 100001").map_err(err)?;
            let rows=crate::query::collect_bounded(&mut q,[map],|r|Ok((
                r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?
            )))?;
            let mut candidates=tx.prepare(include_str!("pr_priority_candidates.sql")).map_err(err)?;
            let mut count=0i64;
            for (ordinal,id,kind,file,line,col) in rows {
                if ordinal!=count||count>=n||id.is_empty()||id.len()>512||
                   id.chars().any(char::is_control)||!seen_ids.insert(id.clone()) {
                    return Err("invalid declared site inventory".into());
                }
                count+=1;
                let found=crate::query::collect_bounded(&mut candidates,params![id,file,line,col,kind],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?;
                match found.as_slice(){
                    [(actual,owner)] if (kind=="function"&&actual=="function")||(matches!(kind.as_str(),"region"|"error")&&actual=="site")=>{
                        if affected.contains(owner)&&!unknown_functions.contains(owner){
                            selected.insert(id);
                            no_mapped_sites.remove(owner);
                            if selected.len()>4096{return Err("affected site budget exceeded".into());}
                        }
                    }
                    _=>unmapped_count+=1
                }
            }
            if count!=n{return Err("incomplete declared map inventory".into());}
        }
        let report=json!({"schema":"atto-pr-affected-sites-v1","snapshot_id":actual_snapshot,
            "priority_request":{"map_id":map,"source_tree":tree,"static_manifest_sha256":digest,
                "expected_tests":tests,"affected_sites":selected},
            "unknown_affected_functions":unknown_functions,"affected_functions_without_mapped_sites":no_mapped_sites,
            "unmapped_or_unsupported_map_sites":unmapped_count,"full_inventory_required":true,
            "can_skip_tests":false,"merge_eligible":false,
            "scope":"historical declared function/region/error correspondence only; no complete dependency or current test evidence claim"});
        tx.commit().map_err(err)?;
        Ok(report)
    })
}


/// Failure localization is diagnostic, never release qualification.
/// Count each complete, loss-free, unsaturated uniquely identified test once.
pub fn fault_localization(store: &Store, map: &str, limit: u32) -> Result<Value> {
    if !hex64(map) || !(1..=100).contains(&limit) {
        return Err("invalid failure localization arguments".into());
    }
    crate::query_budget::run(&store.conn, 5000, std::time::Duration::from_secs(3), || {
        let tx = store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest = manifest(&tx)?;
        let (binding, declared): (Option<String>, i64) = tx.query_row(
            "SELECT json_extract(payload,'$.build.static_manifest_sha256'),site_count FROM runtime.cov_maps WHERE map_id=?1",
            [map], |r| Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        if binding.as_deref() != Some(digest.as_str()) {
            return Err("missing or stale static manifest binding".into());
        }
        if !(1..=20000).contains(&declared) {
            return Err("failure localization site budget exceeded".into());
        }
        let total: i64 = tx.query_row(
            "SELECT COUNT(*) FROM (SELECT 1 FROM runtime.cov_runs WHERE map_id=?1 LIMIT 10001)",
            [map], |r|r.get(0)).map_err(err)?;
        if total > 10000 {
            return Err("failure localization run budget exceeded".into());
        }
        let mut ranked = Vec::new();
        let mut passing = 0;
        let mut failing = 0;
        let mut seen = 0;
        {
            let mut q = tx.prepare(include_str!("fault_localization.sql")).map_err(err)?;
            let mut rows = q.query([map]).map_err(err)?;
            while let Some(r) = rows.next().map_err(err)? {
                let ordinal:i64 = r.get(0).map_err(err)?;
                let id:String = r.get(1).map_err(err)?;
                let kind:String = r.get(2).map_err(err)?;
                let file:String = r.get(3).map_err(err)?;
                let line:i64 = r.get(4).map_err(err)?;
                let col:i64 = r.get(5).map_err(err)?;
                let ef:i64 = r.get(6).map_err(err)?;
                let ep:i64 = r.get(7).map_err(err)?;
                failing = r.get::<_,i64>(8).map_err(err)?;
                passing = r.get::<_,i64>(9).map_err(err)?;
                if id.len()>1024 || kind.len()>128 || file.len()>1024 ||
                    ordinal!=seen || ef<0 || ep<0 || ef>failing || ep>passing ||
                    failing<0 || passing<0 || failing+passing>total {
                    return Err("invalid diagnostic coverage inventory".into());
                }
                seen += 1;
                if seen>declared { return Err("coverage inventory exceeds declaration".into()); }
                if ef==0 || passing==0 || failing==0 { continue; }
                // Ochiai: failing hits / sqrt(total failures * all hits).
                // Sort by squared rational score (integer exact comparison).
                let numerator = ef*ef;
                let denominator = failing*(ef+ep);
                ranked.push((numerator,denominator,ordinal,id,kind,file,line,col,ef,ep));
            }
        }
        if seen!=declared { return Err("incomplete coverage inventory".into()); }
        ranked.sort_by(|a,b| (b.0*a.1).cmp(&(a.0*b.1)).then_with(||a.2.cmp(&b.2)));
        let candidate_count=ranked.len();
        ranked.truncate(limit as usize);
        let mut sites=Vec::new();
        for (n,d,ordinal,id,kind,file,line,col,ef,ep) in ranked {
            let mut q=tx.prepare(include_str!("coverage_site_candidates.sql")).map_err(err)?;
            let candidates=q.query_map(params![&id,&file,line,col,&kind],|r|
                Ok(json!({"kind":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"unit":r.get::<_,String>(2)?})))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            let mapping=match candidates.len(){0=>"unmapped",1=>"matched",_=>"ambiguous"};
            sites.push(json!({"ordinal":ordinal,"semantic_id":id,"kind":kind,"file":file,
                "line":line,"column":col,"failing_hits":ef,"passing_hits":ep,
                "failing_not_hit":failing-ef,"passing_not_hit":passing-ep,
                "ochiai":(n as f64/d as f64).sqrt(),"mapping":mapping,"static_candidates":candidates,
                "evidence":"INFERRED"}));
        }
        tx.commit().map_err(err)?;
        Ok(json!({"map_id":map,"static_manifest_sha256":digest,"passing_tests":passing,
            "failing_tests":failing,"excluded_receipts":total-passing-failing,
            "status":if passing==0 || failing==0 {"insufficient_cohort"} else {"ranked"},
            "candidate_count":candidate_count,"truncated":candidate_count>limit as usize,"sites":sites,
            "scope":"statistical association over complete unique-test loss-free unsaturated receipts; not causation, ordered trace, reachability or qualification",
            "can_skip_tests":false}))
    })
}

/// Explain which recorded test receipts hit a single exact semantic site.
/// Failed receipts are diagnostic only; the assertion flag uses qualification views.
pub fn site_test_evidence(store: &Store, map: &str, site: &str, after: &str, limit:u32) -> Result<Value> {
    if !hex64(map) || site.is_empty() || site.len()>512 || site.chars().any(char::is_control)
        || after.len()>512 || after.chars().any(char::is_control) || !(1..=100).contains(&limit) {
        return Err("invalid site evidence arguments".into());
    }
    crate::query_budget::run(&store.conn, 5000, std::time::Duration::from_secs(3), || {
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest=manifest(&tx)?;
        let binding:Option<String>=tx.query_row(
            "SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|r.get(0)).map_err(err)?;
        if binding.as_deref()!=Some(digest.as_str()) { return Err("missing or stale static manifest binding".into()); }
        let (ordinal,kind,file,line,col):(i64,String,String,i64,i64)=tx.query_row(
            "SELECT ordinal,kind,file,line,column_no FROM runtime.cov_sites WHERE map_id=?1 AND semantic_id=?2",
            params![map,site],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(err)?;
        if kind.len()>128 || file.len()>1024 {return Err("oversized site metadata".into());}
        let candidates={
            let mut q=tx.prepare(include_str!("coverage_site_candidates.sql")).map_err(err)?;
            let rows=q.query_map(params![site,&file,line,col,&kind],|r|
                Ok(json!({"kind":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"unit":r.get::<_,String>(2)?})))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            rows
        };
        let mapping=match candidates.len(){0=>"unmapped",1=>"matched",_=>"ambiguous"};
        let mut receipts={
            let mut q=tx.prepare("SELECT r.run_id,r.test_id,r.complete,r.passed,r.lost_events,h.count,
              EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 a WHERE a.map_id=r.map_id AND a.run_id=r.run_id AND a.ordinal=?2),
              EXISTS(SELECT 1 FROM runtime.cov_hits sat WHERE sat.map_id=r.map_id AND sat.run_id=r.run_id AND sat.count>=4294967295),
              EXISTS(SELECT 1 FROM runtime.cov_runs duplicate WHERE duplicate.map_id=r.map_id AND duplicate.test_id=r.test_id COLLATE BINARY AND duplicate.run_id<>r.run_id)
              FROM runtime.cov_runs r LEFT JOIN runtime.cov_hits h ON h.map_id=r.map_id AND h.run_id=r.run_id AND h.ordinal=?2
              WHERE r.map_id=?1 AND r.run_id COLLATE BINARY>?3 ORDER BY r.run_id COLLATE BINARY LIMIT ?4").map_err(err)?;
            let values=q.query_map(params![map,ordinal,after,limit+1],|r|Ok(json!({
                "run_id":r.get::<_,String>(0)?,"test_id":r.get::<_,String>(1)?,
                "complete":r.get::<_,bool>(2)?,"passed":r.get::<_,bool>(3)?,
                "lost_events":r.get::<_,String>(4)?,"hit_count":r.get::<_,Option<i64>>(5)?,
                "has_eligible_assertion":r.get::<_,bool>(6)?,
                "saturated_anywhere":r.get::<_,bool>(7)?,"duplicate_test_receipts":r.get::<_,bool>(8)?
            }))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            values
        };
        if receipts.iter().any(|r|["run_id","test_id","lost_events"].iter().any(|k|r[*k].as_str().is_none_or(|s|s.len()>512||s.chars().any(char::is_control)))) {
            return Err("invalid runtime receipt identifier".into());
        }
        let truncated=receipts.len()>limit as usize;
        receipts.truncate(limit as usize);
        // Preserve every raw receipt; distinguish eligibility for this diagnostic
        // cohort from the existing assertion view and from release qualification.
        let mut contracts=tx.prepare("SELECT a.contract_id,a.passed,
            EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 e
                   WHERE e.map_id=a.map_id AND e.run_id=a.run_id AND e.ordinal=a.ordinal AND e.contract_id=a.contract_id)
            FROM runtime.cov_assertions a WHERE a.map_id=?1 AND a.run_id=?2 AND a.ordinal=?3
            ORDER BY a.contract_id COLLATE BINARY LIMIT 33").map_err(err)?;
        for receipt in &mut receipts {
            let mut reasons=Vec::new();
            if receipt["complete"]!=true {reasons.push("incomplete");}
            if receipt["lost_events"]!="0" {reasons.push("lost_events");}
            if receipt["saturated_anywhere"]==true {reasons.push("saturated_counter");}
            if receipt["duplicate_test_receipts"]==true {reasons.push("duplicate_test_id");}
            let run=receipt["run_id"].as_str().ok_or("invalid run ID")?;
            let mut entries=contracts.query_map(params![map,run,ordinal],|r|
                Ok(json!({"contract_id":r.get::<_,String>(0)?,"passed":r.get::<_,bool>(1)?,
                    "eligible_assertion_receipt":r.get::<_,bool>(2)?})))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            if entries.iter().any(|v|v["contract_id"].as_str().is_none_or(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control))){
                return Err("invalid assertion contract identity".into());
            }
            let more=entries.len()>32;
            entries.truncate(32);
            receipt["diagnostic_cohort_eligible"]=json!(reasons.is_empty());
            receipt["diagnostic_exclusions"]=json!(reasons);
            receipt["assertion_contracts"]=json!(entries);
            receipt["assertion_contracts_truncated"]=json!(more);
        }
        drop(contracts);
        let next=receipts.last().map(|r|r["run_id"].clone());
        tx.commit().map_err(err)?;
        Ok(json!({"map_id":map,"semantic_id":site,"ordinal":ordinal,"static_manifest_sha256":digest,
            "kind":kind,"file":file,"line":line,"column":col,"mapping":mapping,"static_candidates":candidates,
            "receipts":receipts,"truncated":truncated,"next_after":next,
            "scope":"raw per-run observations; null hit_count means no recorded hit, not proof of non-execution; assertions are eligible receipts, not proof of correctness",
            "can_skip_tests":false}))
    })
}

/// Compare exact same-map complete loss-free runs without pretending hit
/// counters are a trace. Count changes are diagnostic, not a temporal order.
pub fn compare_runs(store:&Store,map:&str,left:&str,right:&str,after:i64,limit:u32)->Result<Value>{
    if !hex64(map) || left==right || after< -1 || !(1..=100).contains(&limit)
        || [left,right].iter().any(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control)){
        return Err("invalid run comparison arguments".into());
    }
    crate::query_budget::run(&store.conn,5000,std::time::Duration::from_secs(3),||{
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest=manifest(&tx)?;
        let binding:Option<String>=tx.query_row(
            "SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|r.get(0)).map_err(err)?;
        if binding.as_deref()!=Some(digest.as_str()){return Err("missing or stale static manifest binding".into());}
        let mut runs=Vec::new();
        for id in [left,right] {
            let (test,complete,passed,lost,saturated):(String,bool,bool,String,bool)=tx.query_row(
                "SELECT r.test_id,r.complete,r.passed,r.lost_events,
                 EXISTS(SELECT 1 FROM runtime.cov_hits h WHERE h.map_id=r.map_id AND h.run_id=r.run_id AND (typeof(h.count)<>'integer' OR h.count NOT BETWEEN 1 AND 4294967294))
                 FROM runtime.cov_runs r WHERE r.map_id=?1 AND r.run_id=?2
             AND r.complete=1 AND r.passed IN (0,1)",
                params![map,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(err)?;
            if !complete||lost!="0"||saturated||test.is_empty()||test.len()>512||test.chars().any(char::is_control){
                return Err("run comparison requires complete loss-free unsaturated receipts".into());
            }
            runs.push(json!({"run_id":id,"test_id":test,"passed":passed}));
        }
        let mut rows={
            let mut q=tx.prepare(include_str!("run_difference.sql")).map_err(err)?;
            let values=q.query_map(params![map,left,right,after,limit+1],|r|Ok((
                r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,
                r.get::<_,Option<i64>>(6)?,r.get::<_,Option<i64>>(7)?
            ))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            values
        };
        let truncated=rows.len()>limit as usize;
        rows.truncate(limit as usize);
        let next=rows.last().map(|r|r.0);
        let mut changes=Vec::new();
        for (ordinal,id,kind,file,line,col,l,r) in rows {
            if id.len()>1024||kind.len()>128||file.len()>1024{return Err("oversized site metadata".into());}
            let change=match(l,r){
                (Some(_),None)=>"left_only_hit",
                (None,Some(_))=>"right_only_hit",
                (Some(_),Some(_))=>"different_count",
                _=>return Err("invalid run difference".into()),
            };
            let mut q=tx.prepare(include_str!("coverage_site_candidates.sql")).map_err(err)?;
            let candidates=q.query_map(params![&id,&file,line,col,&kind],|r|
                Ok(json!({"kind":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"unit":r.get::<_,String>(2)?})))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            let mapping=match candidates.len(){0=>"unmapped",1=>"matched",_=>"ambiguous"};
            changes.push(json!({"ordinal":ordinal,"semantic_id":id,"kind":kind,"file":file,"line":line,
                "column":col,"left_count":l,"right_count":r,"change":change,"mapping":mapping,
                "static_candidates":candidates,"evidence":"OBSERVED"}));
        }
        tx.commit().map_err(err)?;
        Ok(json!({"map_id":map,"static_manifest_sha256":digest,"left":runs[0],"right":runs[1],
            "changes":changes,"truncated":truncated,"next_after":next,
            "scope":"same-map counter differences only; no temporal order, causal explanation, reachability or qualification",
            "can_skip_tests":false}))
    })
}


/// Query a specific named test/site/contract obligation. An unrelated passing
/// assertion cannot discharge it. Historical declarations are not proofs.
fn contract_evidence_read(tx:&Connection,map:&str,site:&str,test:&str,contract:&str)->Result<Value>{
        let evidence={
            let mut q=tx.prepare(include_str!("contract_evidence.sql")).map_err(err)?;
            let mut rows=q.query(params![map,site,test,contract]).map_err(err)?;
            let found=match rows.next().map_err(err)?{
                None=>None,
                Some(r)=>Some((r.get::<_,i64>(0).map_err(err)?,r.get::<_,i64>(1).map_err(err)?,
                    r.get::<_,i64>(2).map_err(err)?,r.get::<_,i64>(3).map_err(err)?,
                    r.get::<_,i64>(4).map_err(err)?,r.get::<_,i64>(5).map_err(err)?))
            };
            if rows.next().map_err(err)?.is_some(){return Err("ambiguous declared semantic site".into());}
            found
        };
        let (status,ordinal,receipts)=match evidence {
            None=>("unknown_site",None,None),
            Some((o,n,valid,hit,named,bad))=>{
                if o<0||!(0..=10000).contains(&n)||[valid,hit,named,bad].iter().any(|x|*x<0||*x>n){
                    return Err("contract evidence inventory invalid or over budget".into());
                }
                let status=if n==0{"missing_test_receipt"}
                    else if n!=1{"duplicate_test_receipts"}
                    else if valid!=1{"invalid_execution"}
                    else if bad!=0{"contradictory_assertion"}
                    else if hit==0{"not_observed"}
                    else if named==0{"observed_without_named_assertion"}
                    else {"declared_assertion_match"};
                (status,Some(o),Some(n))
            }
        };

    Ok(json!({"semantic_id":site,"test_id":test,"contract_id":contract,"ordinal":ordinal,
        "receipt_count":receipts,"status":status,"declared_assertion_match":status=="declared_assertion_match"}))
}

pub fn contract_evidence(store:&Store,map:&str,site:&str,test:&str,contract:&str)->Result<Value>{
    if !hex64(map)||[site,test,contract].iter().any(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control)){
        return Err("invalid contract evidence identity".into());
    }
    crate::query_budget::run(&store.conn,5000,std::time::Duration::from_secs(3),||{
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest=manifest(&tx)?;
        let binding:Option<String>=tx.query_row(
            "SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|r.get(0)).map_err(err)?;
        if binding.as_deref()!=Some(digest.as_str()){return Err("missing or stale static manifest binding".into());}
        let mut report=contract_evidence_read(&tx,map,site,test,contract)?;
        report["schema"]=json!("atto-contract-evidence-v1");
        report["map_id"]=json!(map);
        report["static_manifest_sha256"]=json!(digest);
        report["can_skip_tests"]=json!(false);
        report["merge_eligible"]=json!(false);
        report["scope"]=json!("named assertion receipt in a declared historical map; no independent contract authenticity, test-content binding, causal order, reachability or correctness proof");
        tx.commit().map_err(err)?;
        Ok(report)
    })
}
/// Coverage-informed backward static slice, anchored by an exact compiler site.
/// Runtime hits annotate co-located explicit keys, not individual flow edges.
pub fn coverage_slice(store: &Store, map: &str, run: &str, site: &str,
                      depth: u32, limit: u32, failure: bool) -> Result<Value> {
    if !hex64(map) || [run,site].iter().any(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control))
        || !(1..=8).contains(&depth) || !(1..=50).contains(&limit) {
        return Err("invalid coverage slice arguments".into());
    }
    crate::query_budget::run(&store.conn,5000,std::time::Duration::from_secs(3),||{
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest=manifest(&tx)?;
        let report=coverage_slice_read(&tx,map,run,site,depth,limit,failure,&digest)?;
        tx.commit().map_err(err)?;
        Ok(report)
    })
}

// Attached databases can be supplied independently of the producer schema.
// Never allow query_row to choose an arbitrary identity among competing rows.
fn validate_runtime_seed(db:&Connection,map:&str,run:&str,site:&str,ordinal:i64)->Result<()> {
    let valid:bool = db.query_row(
        "SELECT
         (SELECT count(*) FROM runtime.cov_index_maps_v1 WHERE map_id=?1)=1
         AND (SELECT count(*) FROM runtime.cov_runs WHERE map_id=?1 AND run_id=?2)=1
         AND (SELECT count(*) FROM runtime.cov_sites WHERE map_id=?1
              AND (semantic_id=?3 OR ordinal=?4))=1
         AND EXISTS(SELECT 1 FROM runtime.cov_sites WHERE map_id=?1 AND semantic_id=?3 AND ordinal=?4)
         AND (SELECT count(*) FROM runtime.cov_hits WHERE map_id=?1 AND run_id=?2 AND ordinal=?4)<=1",
        params![map,run,site,ordinal],|r|r.get(0)).map_err(err)?;
    if !valid { return Err("ambiguous runtime seed identity".into()); }
    Ok(())
}

fn coverage_slice_read(tx:&Connection,map:&str,run:&str,site:&str,
                       depth:u32,limit:u32,failure:bool,digest:&str)->Result<Value>{
        let binding:Option<String>=tx.query_row(
            "SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|r.get(0)).map_err(err)?;
        if binding.as_deref()!=Some(digest){return Err("missing or stale static manifest binding".into());}
        let (test,complete,passed,lost,saturated):(String,bool,bool,String,bool)=tx.query_row(
            "SELECT r.test_id,r.complete,r.passed,r.lost_events,
             EXISTS(SELECT 1 FROM runtime.cov_hits h WHERE h.map_id=r.map_id AND h.run_id=r.run_id AND (typeof(h.count)<>'integer' OR h.count NOT BETWEEN 1 AND 4294967294))
             FROM runtime.cov_runs r WHERE r.map_id=?1 AND r.run_id=?2
             AND r.complete=1 AND r.passed IN (0,1)",
            params![map,run],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(err)?;
        if !complete || lost!="0" || saturated || test.is_empty() || test.len()>512 || test.chars().any(char::is_control) {
            return Err("slice requires complete loss-free unsaturated run".into());
        }
        if failure && passed {return Err("failure investigation requires a failed run".into());}
        let (ordinal,kind,file,line,col,hit):(i64,String,String,i64,i64,Option<i64>)=tx.query_row(
            "SELECT s.ordinal,s.kind,s.file,s.line,s.column_no,h.count FROM runtime.cov_sites s
             LEFT JOIN runtime.cov_hits h ON h.map_id=s.map_id AND h.ordinal=s.ordinal AND h.run_id=?2
             WHERE s.map_id=?1 AND s.semantic_id=?3",
            params![map,run,site],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).map_err(err)?;
        if !matches!(kind.as_str(),"region"|"error") || !file.ends_with(".atto") || file.len()>1024 ||
            file.chars().any(char::is_control) || line<=0 || col<=0 || ordinal<0 {
            return Err("slice seed requires a supported explicit region/error site".into());
        }
        validate_runtime_seed(tx,map,run,site,ordinal)?;
        if failure && hit.is_none() {return Err("failure seed has no recorded hit".into());}
        let matched={
            let mut q=tx.prepare(include_str!("coverage_site_candidates.sql")).map_err(err)?;
            let rows=q.query_map(params![site,&file,line,col,&kind],|r|r.get::<_,String>(0))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            rows.len()==1 && rows[0]=="site"
        };
        if !matched {return Err("unmapped or ambiguous seed; no positional fallback".into());}
        let at=format!("{file}:{line}");
        let slice=crate::query::Index::new(tx).slice(&at,true,depth as usize,limit as usize)?;
        if slice["at"]!=at {return Err("slice location identity mismatch".into());}
        // Retain the complete returned static slice, never intersect it with
        // the run's hit set. Zero-position facts cannot be runtime linked.
        let stmts=slice["statements"].as_array().ok_or("invalid slice statements")?;
        let mut annotations=Vec::new();
        let mut q=tx.prepare(include_str!("coverage_slice_sites.sql")).map_err(err)?;
        for stmt in stmts {
            crate::query_budget::check()?;
            let loc=stmt["at"].as_str().ok_or("invalid slice location")?;
            let (unit,pos)=loc.rsplit_once(':').ok_or("invalid slice coordinates")?;
            let row=pos.parse::<i64>().map_err(err)?;
            let mut sites=Vec::new();
            if row>0 {
                let rows=q.query_map(params![map,run,unit,row],|r|Ok((
                    r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,
                    r.get::<_,Option<String>>(3)?,r.get::<_,Option<i64>>(4)?,
                    r.get::<_,Option<String>>(5)?,r.get::<_,Option<i64>>(6)?
                ))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
                let truncated=rows.len()>32;
                for (key,owner,column,coverage,ordinal,kind,count) in rows.into_iter().take(32) {
                    if key.len()>1024||owner.len()>1024{return Err("oversized static site identity".into());}
                    sites.push(json!({"semantic_id":key,"owner":owner,"column":column,
                        "static_coverage":coverage,"ordinal":ordinal,"kind":kind,"hit_count":count,
                        "observation":if ordinal.is_none(){"unknown_unmapped"}else if count.is_some(){"observed_hit"}else{"no_recorded_hit"}}));
                }
                annotations.push(json!({"at":loc,"sites":sites,"truncated":truncated,
                    "status":if sites.is_empty(){"unknown_no_explicit_site"}else{"explicit_site_annotations"}}));
            }else{
                annotations.push(json!({"at":loc,"sites":sites,"truncated":false,"status":"unknown_position"}));
            }
        }
        drop(q);
        // The failure pilot reports assertion outcomes at the caller-selected
        // seed, including failed receipts. No assertion is promoted to proof.
        let mut contracts={
            let mut q=tx.prepare("SELECT contract_id,passed FROM runtime.cov_assertions
                WHERE map_id=?1 AND run_id=?2 AND ordinal=?3 ORDER BY contract_id COLLATE BINARY LIMIT 33").map_err(err)?;
            let rows=q.query_map(params![map,run,ordinal],|r|Ok(json!({"contract_id":r.get::<_,String>(0)?,"passed":r.get::<_,bool>(1)?})))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            rows
        };
        if contracts.iter().any(|v|v["contract_id"].as_str().is_none_or(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control))){
            return Err("invalid assertion contract identity".into());
        }
        let more=contracts.len()>32;
        contracts.truncate(32);
        let report=json!({"schema":if failure{"atto-failure-investigation-seed-v1"}else{"atto-coverage-slice-v1"},
            "map_id":map,"static_manifest_sha256":digest,"run_id":run,"test_id":test,"passed":passed,
            "seed":{"semantic_id":site,"ordinal":ordinal,"kind":kind,"file":file,"line":line,"column":col,"hit_count":hit},
            "evidence_basis":{"location":"exact_site_key_and_coordinates","context":"static_backward_slice",
                "counter":if hit.is_some() {"observed_hit"} else {"no_recorded_hit"},"causality_established":false},
            "static_slice":slice,"runtime_annotations":annotations,"seed_assertions":contracts,
            "seed_assertions_truncated":more,"can_skip_tests":false,"merge_eligible":false,
            "scope":"line-granular backward static slice with co-located exact-key site observations; not dynamic causality, complete dependency analysis, proof or release qualification"});
        if serde_json::to_vec(&report).map_err(err)?.len()>262144 {
            return Err("coverage slice output exceeds byte budget; reduce limit or depth".into());
        }
        Ok(report)
}


/// Review an independently supplied, nonempty obligation inventory in one
/// read transaction. No missing/unknown rows are dropped or treated as proof.
pub fn contract_inventory(store:&Store,request:&Value)->Result<Value>{
    use std::collections::{BTreeSet,BTreeMap};
    let obj=request.as_object().ok_or("expected inventory request object")?;
    if !(4..=5).contains(&obj.len())||obj.keys().any(|k|!["map_id","snapshot_id","static_manifest_sha256","obligations","content_binding"].contains(&k.as_str())){
        return Err("invalid contract inventory fields".into());
    }
    let map=request["map_id"].as_str().ok_or("missing map ID")?;
    let expected_snapshot=request["snapshot_id"].as_str().ok_or("missing snapshot ID")?;
    let expected_manifest=request["static_manifest_sha256"].as_str().ok_or("missing static manifest")?;
    if ![map,expected_snapshot,expected_manifest].iter().all(|s|hex64(s)){
        return Err("invalid pinned contract inventory identity".into());
    }
    let entries=request["obligations"].as_array().ok_or("missing obligations array")?;
    if entries.is_empty()||entries.len()>64{return Err("contract inventory must contain 1..64 obligations".into());}
    let mut obligations=BTreeSet::new();
    for entry in entries{
        let fields=entry.as_object().ok_or("expected obligation object")?;
        if fields.len()!=3||fields.keys().any(|k|!["semantic_id","test_id","contract_id"].contains(&k.as_str())){
            return Err("invalid obligation fields".into());
        }
        let ids=["semantic_id","test_id","contract_id"].map(|k|entry[k].as_str().unwrap_or(""));
        if ids.iter().any(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control)){
            return Err("invalid obligation identity".into());
        }
        if !obligations.insert((ids[0],ids[1],ids[2])){
            return Err("duplicate obligation".into());
        }
    }
    let content=if let Some(v)=obj.get("content_binding"){
        let o=v.as_object().ok_or("invalid content binding object")?;
        if o.len()!=4||o.keys().any(|k|!["source_tree","artifact_sha256","inventory_sha256","tests"].contains(&k.as_str())){
            return Err("invalid content binding fields".into());
        }
        let tree=v["source_tree"].as_str().ok_or("missing source tree")?;
        let artifact=v["artifact_sha256"].as_str().ok_or("missing artifact digest")?;
        let inventory=v["inventory_sha256"].as_str().ok_or("missing test inventory digest")?;
        if !matches!(tree.len(),40|64)||!tree.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))||
           tree.bytes().all(|b|b==b'0')||!hex64(artifact)||!hex64(inventory){
            return Err("invalid content binding identity".into());
        }
        let tests=v["tests"].as_array().ok_or("missing expected test digests")?;
        if tests.is_empty()||tests.len()>64{return Err("invalid scoped test digest count".into());}
        let mut expected=BTreeMap::new();
        for t in tests{
            if t.as_object().is_none_or(|o|o.len()!=2||!o.contains_key("test_id")||!o.contains_key("test_sha256")){
                return Err("invalid expected test digest fields".into());
            }
            let id=t["test_id"].as_str().ok_or("missing test identity")?;
            let h=t["test_sha256"].as_str().ok_or("missing test digest")?;
            if id.is_empty()||id.len()>512||!id.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.:/-".contains(&b))||
                !hex64(h)||expected.insert(id,h).is_some(){return Err("invalid or duplicate expected test digest".into());}
        }
        let needed:BTreeSet<_>=obligations.iter().map(|(_,t,_)|*t).collect();
        if expected.keys().copied().collect::<BTreeSet<_>>()!=needed{
            return Err("scoped test digest inventory does not equal obligation test set".into());
        }
        Some((tree,artifact,inventory,expected))
    }else{None};
    let canonical:Vec<_>=obligations.iter().map(|(site,test,contract)|json!([site,test,contract])).collect();
    let inventory_sha256=match &content {
        None=>hash(&json!(["atto-contract-inventory-v1",map,expected_snapshot,expected_manifest,canonical]))?,
        Some((tree,artifact,inventory,expected))=>hash(&json!(["atto-bound-contract-inventory-v1",map,expected_snapshot,expected_manifest,canonical,tree,artifact,inventory,expected]))?
    };
    crate::query_budget::run(&store.conn,5000,std::time::Duration::from_secs(3),||{
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let (snapshot,digest,_,_)=pr_snapshot_read(&tx)?;
        if snapshot!=expected_snapshot||digest!=expected_manifest{return Err("stale static snapshot or manifest".into());}
        let binding:Option<String>=tx.query_row(
            "SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|r.get(0)).map_err(err)?;
        if binding.as_deref()!=Some(digest.as_str()){return Err("missing or stale runtime manifest binding".into());}
        if let Some((tree,artifact,_,_))=&content{
            let (actual_tree,actual_artifact):(String,Option<String>)=tx.query_row(
                "SELECT source_tree,json_extract(payload,'$.build.artifact_sha256') FROM runtime.cov_maps WHERE map_id=?1",
                [map],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
            if actual_tree!=*tree||actual_artifact.as_deref()!=Some(*artifact){
                return Err("bound inventory map tree/artifact mismatch".into());
            }
        }
        let mut rows=Vec::new();
        let mut counts:BTreeMap<String,usize>=BTreeMap::new();
        for (site,test,contract) in obligations{
            let mut report=contract_evidence_read(&tx,map,site,test,contract)?;
            if let Some((_,artifact,inventory,expected))=&content{
                let want=*expected.get(test).ok_or("missing scoped test hash")?;
                let binding={
                    let mut q=tx.prepare(include_str!("contract_content_binding.sql")).map_err(err)?;
                    let rows=q.query_map(params![map,test],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?)))
                        .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
                    match rows.as_slice(){
                        []=>"missing_test_receipt",
                        [(_,a,b,c)] if a.is_none()||b.is_none()||c.is_none()=>"unbound",
                        [(_,a,b,c)] if a.as_deref()==Some(want)&&b.as_deref()==Some(*inventory)&&c.as_deref()==Some(*artifact)=>"declared_match",
                        [_]=>"identity_mismatch",
                        _=>"duplicate_test_receipts"
                    }
                };
                report["content_binding_status"]=json!(binding);
                report["expected_test_sha256"]=json!(want);
                if report["declared_assertion_match"]==true && binding!="declared_match"{
                    report["status"]=json!(if binding=="unbound"{"unbound_receipt"}else{"content_binding_mismatch"});
                    report["declared_assertion_match"]=json!(false);
                }
            }
            let status=report["status"].as_str().ok_or("missing obligation status")?;
            *counts.entry(status.to_owned()).or_default()+=1;
            rows.push(report);
        }
        let matched=counts.get("declared_assertion_match").copied().unwrap_or(0);
        let report=json!({"schema":"atto-contract-inventory-review-v1","map_id":map,
            "snapshot_id":snapshot,"static_manifest_sha256":digest,"inventory_sha256":inventory_sha256,
            "obligation_count":rows.len(),"matched_count":matched,"unmatched_count":rows.len()-matched,
            "status_counts":counts,"obligations":rows,"all_declared_obligations_match":matched==entries.len(),
            "can_skip_tests":false,"merge_eligible":false,
            "content_binding_required":content.is_some(),
            "scope":"caller-declared scoped obligations only; optional content binding is a structural declaration match, not whole-inventory qualification, independent completeness, execution authenticity or reachability proof"});
        if serde_json::to_vec(&report).map_err(err)?.len()>262144{return Err("contract inventory output budget exceeded".into());}
        tx.commit().map_err(err)?;
        Ok(report)
    })
}


/// Select mapped observed failure seeds from the complete unique-test cohort,
/// then package their backward slices under one snapshot and one byte budget.
/// This is statistical diagnosis, never causal attribution.
pub fn investigate_failure_auto(store:&Store,map:&str,run:&str,max_seeds:u32,
                                depth:u32,limit:u32,max_bytes:u32)->Result<Value>{
    if !hex64(map)||run.is_empty()||run.len()>512||run.chars().any(char::is_control)
        || !(1..=5).contains(&max_seeds)||!(1..=8).contains(&depth)
        || !(1..=50).contains(&limit)||!(4096..=262144).contains(&max_bytes){
        return Err("invalid automatic investigation arguments".into());
    }
    crate::query_budget::run(&store.conn,5000,std::time::Duration::from_secs(3),||{
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest=manifest(&tx)?;
        let (binding,declared):(Option<String>,i64)=tx.query_row(
            "SELECT static_manifest_sha256,site_count FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        if binding.as_deref()!=Some(digest.as_str()){return Err("missing or stale static manifest binding".into());}
        if !(1..=20000).contains(&declared){return Err("investigation site budget exceeded".into());}
        let total:i64=tx.query_row("SELECT COUNT(*) FROM (SELECT 1 FROM runtime.cov_runs WHERE map_id=?1 LIMIT 10001)",[map],|r|r.get(0)).map_err(err)?;
        if total>10000{return Err("investigation run budget exceeded".into());}
        let actual:i64=tx.query_row("SELECT COUNT(*) FROM (SELECT 1 FROM runtime.cov_sites WHERE map_id=?1 LIMIT 20001)",[map],|r|r.get(0)).map_err(err)?;
        if actual!=declared{return Err("incomplete declared site inventory".into());}
        let test:String=tx.query_row("SELECT test_id FROM runtime.cov_runs WHERE map_id=?1 AND run_id=?2 AND passed=0",params![map,run],|r|r.get(0)).map_err(err)?;
        if test.is_empty()||test.len()>512||test.chars().any(char::is_control){return Err("invalid test identity".into());}
        let (mut failing,mut passing,mut eligible)=(0_i64,0_i64,false);
        let mut ranked=Vec::new();
        {
            let mut q=tx.prepare(include_str!("failure_seed_candidates.sql")).map_err(err)?;
            let mut rows=q.query(params![map,run]).map_err(err)?;
            while let Some(r)=rows.next().map_err(err)?{
                failing=r.get(0).map_err(err)?;
                passing=r.get(1).map_err(err)?;
                eligible=r.get(2).map_err(err)?;
                if failing<0||passing<0||failing+passing>total{return Err("invalid diagnostic cohort".into());}
                let ordinal:Option<i64>=r.get(3).map_err(err)?;
                if let Some(o)=ordinal{
                    let id:String=r.get(4).map_err(err)?;
                    let file:String=r.get(5).map_err(err)?;
                    let line:i64=r.get(6).map_err(err)?;
                    let col:i64=r.get(7).map_err(err)?;
                    let ef:i64=r.get(8).map_err(err)?;
                    let ep:i64=r.get(9).map_err(err)?;
                    if o<0||o>=declared||id.is_empty()||id.len()>512||id.chars().any(char::is_control)
                       ||file.len()>1024||!file.ends_with(".atto")||file.chars().any(char::is_control)
                       ||line<=0||col<=0||ef<=0||ef>failing||ep<0||ep>passing{
                        return Err("invalid failure seed inventory".into());
                    }
                    ranked.push((ef*ef,failing*(ef+ep),o,id,ef,ep));
                }
            }
        }
        if ranked.len()>declared as usize{return Err("failure seed inventory exceeds declaration".into());}
        ranked.sort_by(|a,b|(b.0*a.1).cmp(&(a.0*b.1)).then_with(||a.2.cmp(&b.2)));
        let candidates=ranked.len();
        let status=if !eligible{"target_not_in_diagnostic_cohort"}else if passing==0||failing==0{"insufficient_cohort"}
                   else if candidates==0{"no_mapped_observed_seed"}else{"ranked"};
        let mut report=json!({"schema":"atto-failure-investigation-auto-v1","map_id":map,
            "static_manifest_sha256":digest,"run_id":run,"test_id":test,"status":status,
            "passing_tests":passing,"failing_tests":failing,"excluded_receipts":total-passing-failing,
            "candidate_count":candidates,"selected_count":0,"omitted_candidates":candidates,
            "byte_budget":max_bytes,"budget_truncated":false,"seeds":[],"statements":{},
            "can_skip_tests":false,"merge_eligible":false,
            "scope":"Ochiai association restricted to observed mapped seeds of selected failed run; static slices only, not causal paths, proof or qualification"});
        for (n,d,ordinal,id,ef,ep) in ranked.into_iter().take(max_seeds as usize){
            let mut seed=coverage_slice_read(&tx,map,run,&id,depth,limit,true,&digest)?;
            let statements=seed["static_slice"]["statements"].as_array().ok_or("invalid slice statements")?;
            let mut next=report.clone();
            let mut locations=Vec::new();
            for stmt in statements{
                let loc=stmt["at"].as_str().ok_or("invalid slice location")?;
                let shared=next["statements"].as_object_mut().ok_or("invalid statement index")?;
                if let Some(old)=shared.get(loc){
                    if old!=stmt{return Err("inconsistent source statement within snapshot".into());}
                }else{shared.insert(loc.to_owned(),stmt.clone());}
                locations.push(loc.to_owned());
            }
            seed["static_slice"].as_object_mut().ok_or("invalid slice")?.remove("statements");
            seed["static_slice"]["statement_locations"]=json!(locations);
            seed["ranking"]=json!({"ordinal":ordinal,"failing_hits":ef,"passing_hits":ep,
                "ochiai":(n as f64/d as f64).sqrt(),"evidence":"INFERRED"});
            let count={
                let seeds=next["seeds"].as_array_mut().ok_or("invalid seed inventory")?;
                seeds.push(seed);
                seeds.len()
            };
            next["selected_count"]=json!(count);
            next["omitted_candidates"]=json!(candidates-count);
            if serde_json::to_vec(&next).map_err(err)?.len()>max_bytes as usize{
                report["budget_truncated"]=json!(true);
                break;
            }
            report=next;
        }
        if serde_json::to_vec(&report).map_err(err)?.len()>max_bytes as usize{
            return Err("investigation metadata exceeds byte budget".into());
        }
        tx.commit().map_err(err)?;
        Ok(report)
    })
}

/// Compare the union of returned named seed assertion receipts. A missing
/// receipt in a truncated side is unknown, never asserted absent. No
/// assertion authenticity or semantic equivalence is inferred.
fn assertion_differences(left:&Value,right:&Value)->Result<Value>{
    use std::collections::BTreeMap;
    fn inventory(v:&Value)->Result<(BTreeMap<String,bool>,bool)>{
        let truncated=v["seed_assertions_truncated"].as_bool().ok_or("invalid assertion truncation flag")?;
        let rows=v["seed_assertions"].as_array().ok_or("invalid assertion inventory")?;
        if rows.len()>32 || (truncated&&rows.len()!=32){return Err("invalid assertion inventory bounds".into());}
        let mut out=BTreeMap::new();
        for row in rows{
            let id=row["contract_id"].as_str().filter(|s|!s.is_empty()&&s.len()<=512&&!s.chars().any(char::is_control)).ok_or("invalid assertion identity")?;
            let passed=row["passed"].as_bool().ok_or("invalid assertion outcome")?;
            if out.insert(id.to_owned(),passed).is_some(){return Err("duplicate assertion identity".into());}
        }
        Ok((out,truncated))
    }
    let (l,lt)=inventory(left)?;
    let (r,rt)=inventory(right)?;
    let keys:std::collections::BTreeSet<_>=l.keys().chain(r.keys()).collect();
    let mut rows=Vec::new();
    for id in keys{
        let a=l.get(id).copied();
        let b=r.get(id).copied();
        let state=|v:Option<bool>,truncated:bool|match v{
            Some(true)=>"passed",Some(false)=>"failed",None if truncated=>"unknown_truncated",None=>"not_recorded"
        };
        let comparison=match(a,b){
            (Some(a),Some(b)) if a==b=>"same_recorded_outcome",
            (Some(_),Some(_))=>"changed_recorded_outcome",
            (Some(_),None) if rt=>"unknown_right",
            (None,Some(_)) if lt=>"unknown_left",
            (Some(_),None)=>"left_only_recorded",
            (None,Some(_))=>"right_only_recorded",
            _=>return Err("empty assertion comparison".into())
        };
        rows.push(json!({"contract_id":id,"left":state(a,lt),"right":state(b,rt),"comparison":comparison}));
    }
    Ok(json!({"rows":rows,"complete_returned_inventory":!lt&&!rt,"left_truncated":lt,"right_truncated":rt,
        "scope":"raw named assertion receipts at the same seed; not proof or independent test authenticity"}))
}

/// Differential static slice: same map and seed, two explicit run receipts.
/// A difference in counters is neither a difference in static dependencies
/// nor a claim about execution order or causal influence.
pub fn differential_slice(store:&Store,map:&str,left:&str,right:&str,site:&str,
                          depth:u32,limit:u32)->Result<Value>{
    if !hex64(map)||left==right||[left,right,site].iter().any(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control))
       || !(1..=8).contains(&depth)||!(1..=50).contains(&limit){
        return Err("invalid differential slice arguments".into());
    }
    crate::query_budget::run(&store.conn,5000,std::time::Duration::from_secs(3),||{
        let tx=store.conn.unchecked_transaction().map_err(err)?;
        check_runtime(&tx)?;
        let digest=manifest(&tx)?;
        let l=coverage_slice_read(&tx,map,left,site,depth,limit,false,&digest)?;
        let r=coverage_slice_read(&tx,map,right,site,depth,limit,false,&digest)?;
        if l["static_slice"]!=r["static_slice"]{
            return Err("inconsistent static slice within snapshot".into());
        }
        let ls=l["runtime_annotations"].as_array().ok_or("invalid left annotations")?;
        let rs=r["runtime_annotations"].as_array().ok_or("invalid right annotations")?;
        if ls.len()!=rs.len(){return Err("inconsistent annotation inventory".into());}
        let mut annotations=Vec::new();
        for (x,y) in ls.iter().zip(rs){
            for field in ["at","status","truncated"] {
                if x[field]!=y[field]{return Err("inconsistent annotation metadata".into());}
            }
            let xs=x["sites"].as_array().ok_or("invalid left site inventory")?;
            let ys=y["sites"].as_array().ok_or("invalid right site inventory")?;
            if xs.len()!=ys.len(){return Err("inconsistent site inventory".into());}
            let mut sites=Vec::new();
            for (p,q) in xs.iter().zip(ys){
                let mut meta=p.clone();
                let mut other=q.clone();
                for value in [&mut meta,&mut other]{
                    let obj=value.as_object_mut().ok_or("invalid site annotation")?;
                    obj.remove("hit_count");
                    obj.remove("observation");
                }
                if meta!=other{return Err("inconsistent exact site identity".into());}
                let count=|v:&Value|->Result<Option<i64>>{
                    match v.get("hit_count"){
                        Some(Value::Null)=>Ok(None),
                        Some(n)=>n.as_i64().filter(|n|(1..4294967295_i64).contains(n)).map(Some).ok_or("invalid diagnostic count".into()),
                        None=>Err("missing diagnostic count".into())
                    }
                };
                let a=count(p)?;
                let b=count(q)?;
                let mapped=!meta["ordinal"].is_null();
                if !mapped&&(a.is_some()||b.is_some()){return Err("unmapped site with hit".into());}
                let comparison=if !mapped{"unknown_unmapped"}else{match(a,b){
                    (None,None)=>"neither_recorded",
                    (Some(_),None)=>"left_only_hit",
                    (None,Some(_))=>"right_only_hit",
                    (Some(a),Some(b)) if a==b=>"same_recorded_count",
                    (Some(_),Some(_))=>"different_recorded_count"
                }};
                meta["left_hit_count"]=json!(a);
                meta["right_hit_count"]=json!(b);
                meta["comparison"]=json!(comparison);
                sites.push(meta);
            }
            annotations.push(json!({"at":x["at"],"status":x["status"],"truncated":x["truncated"],"sites":sites}));
        }
        let assertion_comparison=assertion_differences(&l,&r)?;
        let report=json!({"schema":"atto-differential-static-slice-v1","map_id":map,"static_manifest_sha256":digest,
            "left":{"run_id":left,"test_id":l["test_id"],"passed":l["passed"],"seed":l["seed"],"seed_assertions":l["seed_assertions"],"seed_assertions_truncated":l["seed_assertions_truncated"]},
            "right":{"run_id":right,"test_id":r["test_id"],"passed":r["passed"],"seed":r["seed"],"seed_assertions":r["seed_assertions"],"seed_assertions_truncated":r["seed_assertions_truncated"]},
            "static_slice":l["static_slice"],"runtime_annotations":annotations,"assertion_comparison":assertion_comparison,"can_skip_tests":false,"merge_eligible":false,
            "scope":"same-map counter differences on a shared line-granular static slice; missing hits and mappings are not proof of non-execution; no temporal divergence or causation"});
        if serde_json::to_vec(&report).map_err(err)?.len()>262144{
            return Err("differential slice output exceeds byte budget; reduce limit or depth".into());
        }
        tx.commit().map_err(err)?;
        Ok(report)
    })
}

#[cfg(test)]
mod differential_assertion_tests{
    use super::*;
    #[test]
    fn compare_assertions_with_explicit_truncation(){
        let left=json!({"seed_assertions":[{"contract_id":"a","passed":true},{"contract_id":"b","passed":false}],
            "seed_assertions_truncated":false});
        let mut rows=vec![json!({"contract_id":"a","passed":false})];
        for i in 0..31 {rows.push(json!({"contract_id":format!("c{i:02}"),"passed":true}));}
        let right=json!({"seed_assertions":rows,"seed_assertions_truncated":true});
        let got=assertion_differences(&left,&right).unwrap();
        assert_eq!(got["complete_returned_inventory"],false);
        assert_eq!(got["rows"][0],json!({"contract_id":"a","left":"passed","right":"failed","comparison":"changed_recorded_outcome"}));
        assert_eq!(got["rows"][1],json!({"contract_id":"b","left":"failed","right":"unknown_truncated","comparison":"unknown_right"}));
        let swapped=assertion_differences(&right,&left).unwrap();
        assert_eq!(swapped["rows"][1]["comparison"],"unknown_left");
        let duplicate=json!({"seed_assertions":[{"contract_id":"a","passed":true},{"contract_id":"a","passed":false}],
            "seed_assertions_truncated":false});
        assert!(assertion_differences(&duplicate,&right).is_err());
        let bad=json!({"seed_assertions":[],"seed_assertions_truncated":true});
        assert!(assertion_differences(&left,&bad).is_err());

    }
}

#[test]
fn runtime_seed_requires_one_identity_in_both_directions() {
    let db=Connection::open_in_memory().unwrap();
    db.execute_batch("ATTACH ':memory:' AS runtime;
        CREATE TABLE runtime.cov_index_maps_v1(map_id);
        CREATE TABLE runtime.cov_runs(map_id,run_id);
        CREATE TABLE runtime.cov_sites(map_id,semantic_id,ordinal);
        CREATE TABLE runtime.cov_hits(map_id,run_id,ordinal);
        INSERT INTO runtime.cov_index_maps_v1 VALUES('m');
        INSERT INTO runtime.cov_runs VALUES('m','r');
        INSERT INTO runtime.cov_sites VALUES('m','s',1),('other','s',1);
        INSERT INTO runtime.cov_hits VALUES('m','r',1);").unwrap();
    for mutation in [
        "INSERT INTO runtime.cov_index_maps_v1 VALUES('m')",
        "INSERT INTO runtime.cov_runs VALUES('m','r')",
        "INSERT INTO runtime.cov_sites VALUES('m','s',2)",
        "INSERT INTO runtime.cov_sites VALUES('m','other',1)",
        "INSERT INTO runtime.cov_hits VALUES('m','r',1)",
    ] {
        validate_runtime_seed(&db,"m","r","s",1).unwrap();
        db.execute_batch("SAVEPOINT fixture").unwrap();
        db.execute(mutation,[]).unwrap();
        assert!(validate_runtime_seed(&db,"m","r","s",1).is_err());
        db.execute_batch("ROLLBACK TO fixture; RELEASE fixture").unwrap();
    }
}

/// Join a selected failing observation to its compiler owner, structural callers
/// and other tests with a recorded hit. All reads share the same transaction.
pub fn incident(store: &Store, map: &str, run: &str, site: &str) -> Result<Value> {
    if !hex64(map) || [run,site].iter().any(|s| s.is_empty() || s.len()>512 || s.chars().any(char::is_control)) {
        return Err("invalid incident identity".into());
    }
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    check_runtime(&tx)?;
    let digest = manifest(&tx)?;
    let seed = coverage_slice_read(&tx,map,run,site,3,12,true,&digest)?;
    let ordinal = seed["seed"]["ordinal"].as_i64().ok_or("missing site ordinal")?;
    let (key, name, owner, source, receipt):(String,String,String,String,String) = tx.query_row(
        "SELECT k.fn,f.qname,f.owner,u.sha256,r.fact_sha256
         FROM site_keys k JOIN functions f ON f.unit_id=k.unit_id AND f.key=k.fn
         JOIN units u ON u.id=k.unit_id JOIN unit_fact_receipts r ON r.unit_id=u.id
         WHERE k.key=?1 AND u.outcome='accepted' AND f.rejected IS NULL",
        [site],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(err)?;
    if !hex64(&source) || !hex64(&receipt) { return Err("missing compiler provenance".into()); }
    let callers = crate::query::Index::new(&tx).call_tree(&key,true,2,16)?;
    let mut observed = {
        let mut q = tx.prepare(
            "SELECT r.run_id,r.test_id,r.passed,h.count FROM runtime.cov_runs r
             JOIN runtime.cov_hits h ON h.map_id=r.map_id AND h.run_id=r.run_id
             WHERE r.map_id=?1 AND h.ordinal=?2 AND r.complete=1 AND r.lost_events='0'
             AND r.passed IN (0,1) AND typeof(h.count)='integer' AND h.count BETWEEN 1 AND 4294967294
             ORDER BY r.run_id COLLATE BINARY LIMIT 17").map_err(err)?;
        crate::query::collect_bounded(&mut q,params![map,ordinal],|r|Ok(json!({
            "run_id":r.get::<_,String>(0)?,"test_id":r.get::<_,String>(1)?,
            "passed":r.get::<_,bool>(2)?,"hits":r.get::<_,i64>(3)?
        })))?
    };
    if observed.windows(2).any(|p|p[0]["run_id"]==p[1]["run_id"]) ||
        observed.iter().any(|row|["run_id","test_id"].iter().any(|field|
            row[*field].as_str().is_none_or(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control)))) {
        return Err("ambiguous incident test receipts".into());
    }
    // A second row can disagree about eligibility and disappear from the
    // filtered join. Check identity before using a test as evidence.
    for row in &observed {
        let id=row["run_id"].as_str().ok_or("missing observed run")?;
        validate_runtime_seed(&tx,map,id,site,ordinal)?;
    }
    let truncated = observed.len()>16;
    observed.truncate(16);
    let report = json!({
        "schema":"atto-index-incident-v1","evidence":seed,
        "function":{"key":key,"name":name,"owner":owner,"source_sha256":source,"fact_sha256":receipt},
        "candidate_callers":callers,"observed_tests":observed,"tests_truncated":truncated,
        "causality_established":false,"can_skip_tests":false,
        "scope":"Recorded site hits and static callers. A hit alone does not establish a failing assertion or actor execution order."
    });
    if serde_json::to_vec(&report).map_err(err)?.len()>110_000 {
        return Err("incident exceeds response budget; query the evidence separately".into());
    }
    tx.commit().map_err(err)?;
    Ok(report)
}
