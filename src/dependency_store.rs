//! Persistent compiler-declared function manifest, closed-unit v1 profile.
//! Separate and combined publication of declared facts and manifests.
//! NOT linked package support or compiler attestation.
use crate::{err,Result,dependencies::{self,Dependency,Dimension,Entry,Fingerprints,Manifest},store::Store};
use rusqlite::{params,Connection,OptionalExtension};
use std::collections::{BTreeMap,BTreeSet};

#[derive(Debug,Clone,Eq,PartialEq)]
pub struct Snapshot {pub generation:i64,pub config_sha256:String,pub facts_sha256:String,pub manifest:Manifest}
#[derive(Debug,Clone,Eq,PartialEq)]
pub struct Publication {pub generation:i64,pub rewritten:usize,pub removed:usize}
fn dimension(s:&str)->Result<Dimension>{match s{
    "interface"=>Ok(Dimension::Interface),"implementation"=>Ok(Dimension::Implementation),
    "analysis"=>Ok(Dimension::Analysis),_=>Err("invalid dependency dimension".into())}}
fn label(d:Dimension)->&'static str{match d{
    Dimension::Interface=>"interface",Dimension::Implementation=>"implementation",Dimension::Analysis=>"analysis"}}
fn config(db:&Connection)->Result<String>{
    let value:Option<String>=db.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'",[],|r|r.get(0)).optional().map_err(err)?;
    Ok(crate::update::hex_sha256(value.ok_or("no compiler refresh identity; run update")?.as_bytes()))
}
fn fact_digest(db:&Connection)->Result<String>{
    let mut st=db.prepare("SELECT u.path,u.sha256,r.fact_sha256 FROM units u LEFT JOIN unit_fact_receipts r ON r.unit_id=u.id ORDER BY u.path COLLATE BINARY").map_err(err)?;
    let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).map_err(err)?;
    let mut material=Vec::new();
    for row in rows{
        let (path,source,facts)=row.map_err(err)?;
        let facts=facts.ok_or("missing unit fact receipt; rebuild index")?;
        for hash in [&source,&facts]{
            if hash.len()!=64 || !hash.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)){
                return Err("invalid unit receipt digest".into());
            }
        }
        material.push((path,source,facts));
    }
    let bytes=serde_json::to_vec(&("atto-dependency-facts-v1",material)).map_err(err)?;
    Ok(crate::update::hex_sha256(&bytes))
}
/// Capture the canonical current fact inventory, in one read transaction.
/// This is a digest of stored source and fact receipts, not raw DB attestation.
pub fn capture_fact_digest(store:&Store)->Result<String>{
    store.read_snapshot(|s|fact_digest(&s.conn))
}
/// Canonical declared static manifest material and receipt pins captured
/// together from one trusted local index read snapshot. Not attestation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteSnapshotPins {
    pub manifest_bytes: Vec<u8>,
    pub manifest_sha256: String,
    pub facts_sha256: String,
    pub config_sha256: String,
}

pub fn capture_site_snapshot(store: &Store) -> Result<SiteSnapshotPins> {
    store.with_query_budget(|| store.read_snapshot(|s| {
        let manifest_bytes = crate::coverage::manifest_bytes(&s.conn)?;
        if manifest_bytes.len() > 16 * 1024 * 1024 {
            return Err("site manifest byte budget exceeded".into());
        }
        let manifest_sha256 = crate::update::hex_sha256(&manifest_bytes);
        Ok(SiteSnapshotPins {
            manifest_bytes,
            manifest_sha256,
            facts_sha256: fact_digest(&s.conn)?,
            config_sha256: config(&s.conn)?,
        })
    }))
}

/// Read a compiler-issued site key against the same pinned fact snapshot.
/// This is declared membership in a trusted local index, not producer
/// authentication, source equivalence or proof of guest execution.
/// Missing or mismatched snapshot pins are errors; a missing key is false.
pub fn site_membership(store: &Store, expected_manifest: &str,
    expected_facts: &str, expected_config: &str, unit: &str,
    local_site: &str) -> Result<bool> {
    for digest in [expected_manifest, expected_facts, expected_config] {
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err("invalid site snapshot digest".into());
        }
    }
    crate::facts::validate_unit_path(unit)?;
    if unit.len() > 512 || local_site.len() > 512 || local_site.contains("::") ||
        local_site.chars().any(char::is_control) {
        return Err("invalid site identity".into());
    }
    let (owner, ordinal) = local_site.rsplit_once("/site/").ok_or("invalid site identity")?;
    if owner.is_empty() || ordinal.is_empty() || !ordinal.bytes().all(|b| b.is_ascii_digit()) ||
        (ordinal.len() > 1 && ordinal.starts_with('0')) || ordinal.parse::<u64>().is_err() {
        return Err("invalid site identity".into());
    }
    let key = format!("{unit}::{local_site}");
    let owner = format!("{unit}::{owner}");
    store.with_query_budget(|| store.read_snapshot(|s| {
        if crate::coverage::manifest(&s.conn)? != expected_manifest ||
            fact_digest(&s.conn)? != expected_facts || config(&s.conn)? != expected_config {
            return Err("stale or mismatched site snapshot".into());
        }
        let found: bool = s.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM site_keys k JOIN units u ON u.id=k.unit_id JOIN functions f ON f.unit_id=k.unit_id AND f.key=k.fn WHERE u.path=?1 AND k.key=?2 AND k.fn=?3 AND u.outcome='accepted' AND f.rejected IS NULL)",
            params![unit,key,owner], |r| r.get(0)).map_err(err)?;
        Ok(found)
    }))
}

fn load(db:&Connection)->Result<Option<Snapshot>>{
    let meta:Option<(i64,String,String)>=db.query_row("SELECT fact_generation,config_sha256,facts_sha256 FROM dep_snapshot_v1 WHERE singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(err)?;
    let mut manifest=Manifest::new();
    let mut st=db.prepare("SELECT id,interface_sha256,implementation_sha256,analysis_sha256 FROM dep_declaration_v1").map_err(err)?;
    let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,Fingerprints{interface:r.get(1)?,implementation:r.get(2)?,analysis:r.get(3)?}))).map_err(err)?;
    for row in rows {let (id,fingerprints)=row.map_err(err)?;manifest.insert(id,Entry{fingerprints,dependencies:BTreeSet::new()});}
    let mut st=db.prepare("SELECT owner,target,dimension,consumed_sha256 FROM dep_consumed_v1").map_err(err)?;
    let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))).map_err(err)?;
    for row in rows {let (owner,target,dim,consumed)=row.map_err(err)?;
        manifest.get_mut(&owner).ok_or("orphan dependency owner")?.dependencies.insert(Dependency{target,dimension:dimension(&dim)?,consumed});
    }
    dependencies::validate(&manifest)?;
    match meta {
        Some((generation,config_sha256,facts_sha256))=>Ok(Some(Snapshot{generation,config_sha256,facts_sha256,manifest})),
        None if manifest.is_empty()=>Ok(None),
        None=>Err("orphan dependency manifest".into())
    }
}
fn inventory(db:&Connection)->Result<BTreeMap<String,i64>>{
    let bad:i64=db.query_row("SELECT COUNT(*) FROM units WHERE outcome!='accepted' OR diagnostic IS NOT NULL",[],|r|r.get(0)).map_err(err)?;
    if bad!=0{return Err("dependency snapshot requires accepted units".into());}
    let bad:i64=db.query_row("SELECT COUNT(*) FROM functions WHERE coverage!='full' OR gaps!='[]' OR rejected IS NOT NULL",[],|r|r.get(0)).map_err(err)?;
    if bad!=0{return Err("dependency snapshot requires declared-full functions".into());}
    let mut st=db.prepare("SELECT f.key,u.generation FROM functions f JOIN units u ON u.id=f.unit_id").map_err(err)?;
    let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}
fn check_inventory(m:&Manifest,inv:&BTreeMap<String,i64>)->Result<()>{
    if !m.keys().eq(inv.keys()){return Err("manifest must enumerate exactly all indexed functions".into());}
    // v1 is closed-unit only. Synthetic lookup identities and linked calls
    // need their own compiler admission protocol before this restriction lifts.
    for (id,e) in m{
        let (unit,_)=id.split_once("::").ok_or("expected qualified function key")?;
        crate::facts::validate_unit_path(unit)?;
        for dep in &e.dependencies{
            if dep.target.split_once("::").map(|(u,_)|u)!=Some(unit){
                return Err("linked dependency manifests not admitted by closed-unit v1".into());
            }
        }
    }
    Ok(())
}
// Independent lower bound on the declared manifest: every compiler-recorded
// exact direct call to an indexed callable consumes at least its interface.
// This is not a completeness proof for other lookup, body or analysis inputs.
fn check_known_calls(db: &Connection, manifest: &Manifest) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT DISTINCT c.fn,c.callee FROM calls c JOIN functions f ON f.key=c.callee
         WHERE c.call_kind='call' AND c.certainty='EXACT'"
    ).map_err(err)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).map_err(err)?;
    for row in rows {
        let (owner,target) = row.map_err(err)?;
        let entry = manifest.get(&owner).ok_or("exact call has unknown owner")?;
        if !entry.dependencies.iter().any(|d| d.target == target && d.dimension == Dimension::Interface) {
            return Err(format!("missing interface dependency for exact indexed call {owner} -> {target}"));
        }
    }
    Ok(())
}
/// Read a manifest only if it is bound to the current facts/configuration.
/// None means no published manifest. Stale is an error, never current data.
pub fn current(store:&Store)->Result<Option<Snapshot>>{
    store.read_snapshot(current_read)
}

fn current_read(s:&Store)->Result<Option<Snapshot>>{
    let Some(snap)=load(&s.conn)? else{return Ok(None)};
    if snap.generation!=s.generation()? || snap.config_sha256!=config(&s.conn)? || snap.facts_sha256!=fact_digest(&s.conn)?{
        return Err("dependency manifest stale; republish after analysis".into());
    }
    check_inventory(&snap.manifest,&inventory(&s.conn)?)?;
    check_known_calls(&s.conn,&snap.manifest)?;
    Ok(Some(snap))
}

// Separate digest domain; bind ordered keys, all three dimensions, and every
// consumed edge including its dimension and target fingerprint.
fn manifest_digest(manifest:&Manifest)->Result<String>{
    let rows:Vec<_>=manifest.iter().map(|(id,e)|{
        let f=&e.fingerprints;
        let edges:Vec<_>=e.dependencies.iter().map(|d|(&d.target,label(d.dimension),&d.consumed)).collect();
        (id,&f.interface,&f.implementation,&f.analysis,edges)
    }).collect();
    Ok(crate::update::hex_sha256(&serde_json::to_vec(&("atto-pr-dependency-manifest-v1",rows)).map_err(err)?))
}

/// Compare independently pinned evidence in a single SQLite read snapshot.
/// No compiler execution, publication, remote membership or completeness claim.
pub fn pr_dependency_receipt(store:&Store,expected:[&str;5])->Result<serde_json::Value>{
    if expected.iter().any(|s|s.len()!=64 || !s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))){
        return Err("invalid expected dependency receipt digest".into());
    }
    store.read_snapshot(|s|{
        let (static_id,static_manifest,_,_)=crate::coverage::pr_snapshot_read(&s.conn)?;
        let snap=current_read(s)?.ok_or("no published dependency manifest")?;
        let manifest=manifest_digest(&snap.manifest)?;
        if [static_id.as_str(),static_manifest.as_str(),snap.config_sha256.as_str(),snap.facts_sha256.as_str(),manifest.as_str()]!=expected{
            return Err("stale or mismatched candidate dependency receipt".into());
        }
        Ok(serde_json::json!({"schema":"atto-pr-dependency-receipt-v1",
            "static_snapshot_id":static_id,"static_manifest_sha256":static_manifest,
            "config_sha256":snap.config_sha256,"facts_sha256":snap.facts_sha256,
            "dependency_manifest_sha256":manifest,"generation":snap.generation,
            "declarations":snap.manifest.len(),"status":"DECLARED_IDENTITY_MATCH",
            "dependency_complete":false,"can_skip_tests":false,"merge_eligible":false,
            "scope":"one local SQLite snapshot; declared closed-unit receipts and known direct-call lower bound only"}))
    })
}
/// Publish a complete compiler-issued manifest for an already committed fact
/// generation. The caller supplies exact configuration digest and asserted
/// reanalysis receipts. A new/changed unit requires all its functions to
/// have receipts even when their fingerprints did not change.
pub fn publish(store:&mut Store,expected:i64,config_sha256:&str,facts_sha256:&str,new:&Manifest,reanalyzed:&BTreeSet<String>)->Result<Publication>{
    let tx=store.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let result=publish_in_tx(&tx,expected,config_sha256,facts_sha256,new,reanalyzed)?;
    tx.commit().map_err(err)?;
    Ok(result)
}
fn publish_in_tx(tx:&rusqlite::Transaction<'_>,expected:i64,config_sha256:&str,facts_sha256:&str,new:&Manifest,reanalyzed:&BTreeSet<String>)->Result<Publication>{
    dependencies::validate(new)?;
    let generation:String=tx.query_row("SELECT value FROM meta WHERE key='generation'",[],|r|r.get(0)).map_err(err)?;
    if generation.parse::<i64>().map_err(err)?!=expected || config(&tx)?!=config_sha256 || fact_digest(&tx)?!=facts_sha256{
        return Err("facts/configuration changed; retry".into());
    }
    let inv=inventory(&tx)?;
    check_inventory(new,&inv)?;
    check_known_calls(&tx,new)?;
    if reanalyzed.iter().any(|k|!new.contains_key(k)){return Err("receipt names unknown function".into());}
    let old=load(&tx)?;
    if old.as_ref().is_some_and(|x|x.generation>expected){return Err("manifest generation ahead of facts".into());}
    if old.as_ref().is_some_and(|s|s.generation==expected && s.facts_sha256!=facts_sha256){return Err("fact inventory changed without generation advance".into());}
    let empty=Manifest::new();
    let prior=old.as_ref().map(|s|&s.manifest).unwrap_or(&empty);
    let changed=dependencies::verify_dimension_transition(prior,new,reanalyzed)?;
    let all=old.as_ref().is_none_or(|s|s.config_sha256!=config_sha256);
    let floor=old.as_ref().map(|s|s.generation).unwrap_or(-1);
    for (id,g) in &inv{
        if (all || *g>floor) && !reanalyzed.contains(id){
            return Err(format!("missing reanalysis receipt for {id}"));
        }
    }
    if old.as_ref().is_some_and(|s|s.generation==expected && s.config_sha256==config_sha256) && !changed.is_empty(){
        return Err("divergent manifest for current fact generation".into());
    }
    // Remove outgoing dependencies only for changed owners, then removed
    // declarations. Deferred target FK allows cycles and atomic replacement.
    for id in &changed{
        tx.execute("DELETE FROM dep_consumed_v1 WHERE owner=?1",[id]).map_err(err)?;
    }
    let mut removed=0;
    let mut rewritten=0;
    for id in &changed{
        match new.get(id){
            None=>{removed+=tx.execute("DELETE FROM dep_declaration_v1 WHERE id=?1",[id]).map_err(err)?;}
            Some(e)=>{
                let f=&e.fingerprints;
                tx.execute("INSERT INTO dep_declaration_v1(id,interface_sha256,implementation_sha256,analysis_sha256) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET interface_sha256=excluded.interface_sha256,implementation_sha256=excluded.implementation_sha256,analysis_sha256=excluded.analysis_sha256",
                    params![id,f.interface,f.implementation,f.analysis]).map_err(err)?;
                rewritten+=1;
            }
        }
    }
    for id in &changed{
        if let Some(e)=new.get(id){
            for dep in &e.dependencies{
                tx.execute("INSERT INTO dep_consumed_v1(owner,target,dimension,consumed_sha256) VALUES(?1,?2,?3,?4)",
                    params![id,dep.target,label(dep.dimension),dep.consumed]).map_err(err)?;
            }
        }
    }
    if old.as_ref().is_none_or(|s|s.generation!=expected || s.config_sha256!=config_sha256){
        tx.execute("INSERT INTO dep_snapshot_v1(singleton,fact_generation,config_sha256,facts_sha256) VALUES(1,?1,?2,?3) ON CONFLICT(singleton) DO UPDATE SET fact_generation=excluded.fact_generation,config_sha256=excluded.config_sha256,facts_sha256=excluded.facts_sha256",params![expected,config_sha256,facts_sha256]).map_err(err)?;
    }
    Ok(Publication{generation:expected,rewritten,removed})
}

/// A manifest prepared against exact before/after receipt inventories.
/// Receipts are producer assertions, not authenticated analysis.
pub struct CombinedRefresh<'a>{
    pub base_generation:i64,
    pub base_facts_sha256:&'a str,
    /// None only for a store without a published refresh identity.
    pub base_config_sha256:Option<&'a str>,
    pub units:&'a [crate::ingest::PreparedUnit],
    pub removed:&'a [String],
    pub identity:&'a str,
    pub final_facts_sha256:&'a str,
    pub manifest:&'a Manifest,
    pub reanalyzed:&'a BTreeSet<String>,
}
#[derive(Debug,Clone,Eq,PartialEq)]
pub struct CombinedPublication{
    pub fact_rows:usize,
    pub removed_units:usize,
    pub manifest:Publication,
}
/// The caller supplies an independently prepared final inventory digest.
/// Any validation or commit failure rolls back both layers.
pub fn apply_combined(store:&mut Store,change:&CombinedRefresh<'_>)->Result<CombinedPublication>{
    if change.identity.is_empty(){return Err("empty refresh identity".into());}
    let tx=store.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let prior:Option<String>=tx.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'",[],|r|r.get(0)).optional().map_err(err)?;
    let prior=prior.map(|v|crate::update::hex_sha256(v.as_bytes()));
    if prior.as_deref()!=change.base_config_sha256{return Err("base compiler configuration changed; retry".into());}
    if fact_digest(&tx)?!=change.base_facts_sha256{return Err("base fact inventory changed; retry".into());}
    let (fact_rows,removed_units,generation)=crate::ingest::apply_refresh_in_tx(
        &tx,change.base_generation,change.units,change.removed,Some(change.identity))?;
    let cfg=crate::update::hex_sha256(change.identity.as_bytes());
    let manifest=publish_in_tx(&tx,generation,&cfg,change.final_facts_sha256,change.manifest,change.reanalyzed)?;
    tx.commit().map_err(err)?;
    Ok(CombinedPublication{fact_rows,removed_units,manifest})
}

#[cfg(test)]
mod pr_receipt_tests {
    use super::*;
    #[test]
    fn digest_binds_dimensions_edges_and_fingerprints() {
        let a=Fingerprints::new(b"a",b"body",b"analysis");
        let b=Fingerprints::new(b"b",b"body",b"analysis");
        let mut m=Manifest::from([
            ("u::a/0".into(),Entry{fingerprints:a.clone(),dependencies:BTreeSet::new()}),
            ("u::b/0".into(),Entry{fingerprints:b.clone(),dependencies:BTreeSet::new()})]);
        let bare=manifest_digest(&m).unwrap();
        m.get_mut("u::a/0").unwrap().dependencies.insert(Dependency{target:"u::b/0".into(),dimension:Dimension::Interface,consumed:b.interface.clone()});
        let edge=manifest_digest(&m).unwrap();
        assert_ne!(bare,edge);
        m.get_mut("u::a/0").unwrap().dependencies.clear();
        m.get_mut("u::a/0").unwrap().dependencies.insert(Dependency{target:"u::b/0".into(),dimension:Dimension::Implementation,consumed:b.implementation.clone()});
        assert_ne!(edge,manifest_digest(&m).unwrap());
        assert!(dependencies::validate(&m).is_ok());
    }
    #[test]
    fn absent_manifest_never_qualifies() {
        let store=Store::open_memory().unwrap();
        let d="a".repeat(64);
        assert!(pr_dependency_receipt(&store,[&d,&d,&d,&d,&d]).is_err());
        assert!(pr_dependency_receipt(&store,["bad",&d,&d,&d,&d]).is_err());
    }
}
