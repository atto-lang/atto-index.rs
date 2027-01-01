//! Persistent compiler-declared function manifest, closed-unit v1 profile.

//! Separate and combined publication of declared facts and manifests.
//! NOT linked package support or compiler attestation.
use crate::{err,Result,dependencies::{self,Dependency,Dimension,Entry,Fingerprints,Manifest},store::Store};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::Value;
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
    store.with_query_budget(|| store.read_snapshot(|s| site_snapshot(s)))
}
fn site_snapshot(s: &Store) -> Result<SiteSnapshotPins> {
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
}

/// What another tool needs to bind its probes to this index, from one read
/// snapshot: the pins, and for each unit the digest of its source and the keys
/// of its statement sites. Neither authenticates the compiler nor proves a run.
pub fn site_pins(store: &Store, units: &[&str]) -> Result<Value> {
    const MAX_SITES: usize = 10_000;
    if units.is_empty() { return Err("site pins need at least one unit".into()); }
    store.with_query_budget(|| store.read_snapshot(|s| {
        let pins = site_snapshot(s)?;
        let (mut listed, mut total) = (serde_json::Map::new(), 0);
        for unit in units {
            crate::facts::validate_unit_path(unit)?;
            let (id, source): (i64, String) = s.conn.query_row(
                "SELECT id,sha256 FROM units WHERE path=?1 AND outcome='accepted'", [unit], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional().map_err(err)?.ok_or_else(|| format!("the index has no accepted unit {unit}"))?;
            let mut q = s.conn.prepare("SELECT k.key FROM site_keys k JOIN functions f ON f.unit_id=k.unit_id AND f.key=k.fn
                WHERE k.unit_id=?1 AND f.rejected IS NULL ORDER BY k.key COLLATE BINARY LIMIT ?2").map_err(err)?;
            let sites = q.query_map(params![id, (MAX_SITES + 1 - total) as i64], |r| r.get::<_, String>(0)).map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>().map_err(err)?;
            total += sites.len();
            if total > MAX_SITES { return Err(format!("more than {MAX_SITES} sites; name fewer units")); }
            listed.insert((*unit).into(), serde_json::json!({"source_sha256": source, "sites": sites}));
        }
        Ok(serde_json::json!({"schema": "atto-index-site-pins-v1", "manifest_sha256": pins.manifest_sha256,
            "facts_sha256": pins.facts_sha256, "config_sha256": pins.config_sha256, "units": listed}))
    }))
}

/// Read a compiler-issued site key against the same pinned fact snapshot.
/// This is declared membership in a trusted local index, not producer
/// authentication, source equivalence or proof of guest execution.
/// The key names a statement, `<function>/site/<n>`, or a function. Missing or
/// mismatched snapshot pins are errors; a missing key is false.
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
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()) &&
        (s.len() == 1 || !s.starts_with('0')) && s.parse::<u64>().is_ok();
    let statement = local_site.rsplit_once("/site/");
    let valid = match statement {
        Some((owner, ordinal)) => !owner.is_empty() && number(ordinal),
        None => local_site.split_once('/').is_some_and(|(name, arity)| !name.is_empty() &&
            arity.split_once('~').map_or(number(arity), |(arity, n)| number(arity) && number(n))),
    };
    if !valid { return Err("invalid site identity".into()); }
    let owner = statement.map_or(local_site, |(owner, _)| owner);
    let key = format!("{unit}::{local_site}");
    let owner = format!("{unit}::{owner}");
    store.with_query_budget(|| store.read_snapshot(|s| {
        if crate::coverage::manifest(&s.conn)? != expected_manifest ||
            fact_digest(&s.conn)? != expected_facts || config(&s.conn)? != expected_config {
            return Err("stale or mismatched site snapshot".into());
        }
        if statement.is_none() {
            return s.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM functions f JOIN units u ON u.id=f.unit_id WHERE u.path=?1 AND f.key=?2 AND u.outcome='accepted' AND f.rejected IS NULL)",
                params![unit,key], |r| r.get(0)).map_err(err);
        }
        let found: bool = s.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM site_keys k JOIN units u ON u.id=k.unit_id JOIN functions f ON f.unit_id=k.unit_id AND f.key=k.fn WHERE u.path=?1 AND k.key=?2 AND k.fn=?3 AND u.outcome='accepted' AND f.rejected IS NULL)",
            params![unit,key,owner], |r| r.get(0)).map_err(err)?;
        Ok(found)
    }))
}

fn load(db:&Connection)->Result<Option<Snapshot>>{
    // Inspect every row, not only the expected singleton key. A writer
    // with CHECK constraints disabled could otherwise hide corrupt metadata.
    let mut metadata=db.prepare("SELECT singleton,fact_generation,config_sha256,facts_sha256 FROM dep_snapshot_v1").map_err(err)?;
    let mut rows=metadata.query([]).map_err(err)?;
    let meta=if let Some(row)=rows.next().map_err(err)? {
        let singleton:i64=row.get(0).map_err(err)?;
        let generation:i64=row.get(1).map_err(err)?;
        let digest:String=row.get(2).map_err(err)?;
        let facts:String=row.get(3).map_err(err)?;
        if singleton!=1 || generation<0 || digest.len()!=64
            || !digest.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
            || facts.len()!=64 || !facts.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
            || rows.next().map_err(err)?.is_some() {
            return Err("invalid persisted dependency snapshot metadata".into());
        }
        Some((generation,digest,facts))
    } else {None};
    let mut manifest=Manifest::new();

    let mut st=db.prepare("SELECT id,interface_sha256,implementation_sha256,analysis_sha256 FROM dep_declaration_v1").map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Fingerprints {
                    interface: r.get(1)?,
                    implementation: r.get(2)?,
                    analysis: r.get(3)?,
                },
            ))
        })
        .map_err(err)?;
    for row in rows {
        let (id, fingerprints) = row.map_err(err)?;
        manifest.insert(
            id,
            Entry {
                fingerprints,
                dependencies: BTreeSet::new(),
            },
        );
    }
    let mut st = db
        .prepare("SELECT owner,target,dimension,consumed_sha256 FROM dep_consumed_v1")
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(err)?;
    for row in rows {
        let (owner, target, dim, consumed) = row.map_err(err)?;
        manifest
            .get_mut(&owner)
            .ok_or("orphan dependency owner")?
            .dependencies
            .insert(Dependency {
                target,
                dimension: dimension(&dim)?,
                consumed,
            });
    }
    dependencies::validate(&manifest)?;
    match meta {

        Some((generation,config_sha256,facts_sha256))=>Ok(Some(Snapshot{generation,config_sha256,facts_sha256,manifest})),
        None if manifest.is_empty()=>Ok(None),
        None=>Err("orphan dependency manifest".into())

    }
}
fn inventory(db:&Connection,current_generation:i64)->Result<BTreeMap<String,i64>>{
    // Check every unit, including units that declare no functions.
    // SQLite INTEGER affinity alone does not guarantee integer storage.
    let invalid:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM units WHERE typeof(generation)!='integer' OR generation<0 OR generation>?1)",
        [current_generation],|r|r.get(0)).map_err(err)?;
    if invalid{return Err("invalid indexed unit generation".into());}
    // Unit identity is required even if no function contributes to the manifest.
    {
        let mut stmt=db.prepare("SELECT path FROM units").map_err(err)?;
        let paths=stmt.query_map([],|r|r.get::<_,String>(0)).map_err(err)?;
        for path in paths {crate::facts::validate_unit_path(&path.map_err(err)?)?;}
    }
    // An inner join silently discards orphan functions. Reject them before
    // constructing the inventory, even if foreign keys were disabled by an
    // earlier writer.
    let orphan:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM functions f LEFT JOIN units u ON u.id=f.unit_id WHERE u.id IS NULL)",
        [],|r|r.get(0)).map_err(err)?;
    if orphan{return Err("orphan indexed function".into());}
    // A receipt must exist for every unit, even when it declares no functions.
    // Check raw byte length and reject embedded NULs; SQLite text length and
    // pattern matching alone can stop at a NUL. This validates receipt shape,
    // not the digest's correspondence to the original compiler facts.
    let bad_receipt:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM units u LEFT JOIN unit_fact_receipts r ON r.unit_id=u.id
         WHERE r.unit_id IS NULL OR typeof(r.fact_sha256)!='text'
         OR length(CAST(r.fact_sha256 AS BLOB))!=64 OR instr(r.fact_sha256,char(0))!=0
         OR r.fact_sha256 GLOB '*[^0-9a-f]*')",
        [],|r|r.get(0)).map_err(err)?;
    if bad_receipt{return Err("missing or invalid unit fact receipt".into());}
    let orphan_receipt:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM unit_fact_receipts r LEFT JOIN units u ON u.id=r.unit_id WHERE u.id IS NULL)",
        [],|r|r.get(0)).map_err(err)?;
    if orphan_receipt{return Err("orphan unit fact receipt".into());}
    let bad:i64=db.query_row("SELECT COUNT(*) FROM units WHERE outcome!='accepted' OR diagnostic IS NOT NULL",[],|r|r.get(0)).map_err(err)?;
    if bad!=0{return Err("dependency snapshot requires accepted units".into());}
    let bad:i64=db.query_row("SELECT COUNT(*) FROM functions WHERE coverage!='full' OR gaps!='[]' OR rejected IS NOT NULL",[],|r|r.get(0)).map_err(err)?;
    if bad!=0{return Err("dependency snapshot requires declared-full functions".into());}
    let mut st=db.prepare("SELECT f.key,u.generation,u.path FROM functions f JOIN units u ON u.id=f.unit_id").map_err(err)?;
    let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?))).map_err(err)?;
    let mut result=BTreeMap::new();
    for row in rows {
        let (key,generation,path)=row.map_err(err)?;
        crate::facts::validate_unit_path(&path)?;
        let prefix=format!("{path}::");
        let local=key.strip_prefix(prefix.as_str()).ok_or("function key does not match owning unit")?;
        if local.is_empty() || local.contains("::") || local.contains('\0') {
            return Err("invalid local function identity".into());
        }
        result.insert(key,generation);
    }
    // Fact owner and unit must identify the same declared function. A key-only
    // join would allow a row in one source unit to claim another unit's function.
    // These identifiers are fixed by the schema, never derived from input.
    for table in ["bindings","refs","field_refs","calls","flows","guards","sites","site_keys"] {
        let sql=format!("SELECT EXISTS(SELECT 1 FROM {table} t LEFT JOIN functions f
            ON f.key=t.fn AND f.unit_id=t.unit_id WHERE f.key IS NULL)");
        let bad:bool=db.query_row(&sql,[],|r|r.get(0)).map_err(err)?;
        if bad{return Err(format!("invalid function ownership in {table}"));}
    }
    Ok(result)
}
fn check_inventory(m: &Manifest, inv: &BTreeMap<String, i64>) -> Result<()> {
    if !m.keys().eq(inv.keys()) {
        return Err("manifest must enumerate exactly all indexed functions".into());
    }
    // v1 is closed-unit only. Synthetic lookup identities and linked calls
    // need their own compiler admission protocol before this restriction lifts.
    for (id, e) in m {
        let (unit, _) = id
            .split_once("::")
            .ok_or("expected qualified function key")?;
        crate::facts::validate_unit_path(unit)?;
        for dep in &e.dependencies {
            if dep.target.split_once("::").map(|(u, _)| u) != Some(unit) {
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
    let mut stmt = db
        .prepare(
            "SELECT DISTINCT c.fn,c.callee FROM calls c JOIN functions f ON f.key=c.callee
         WHERE c.call_kind='call' AND c.certainty='EXACT'",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(err)?;
    for row in rows {
        let (owner, target) = row.map_err(err)?;
        let entry = manifest.get(&owner).ok_or("exact call has unknown owner")?;
        if !entry
            .dependencies
            .iter()
            .any(|d| d.target == target && d.dimension == Dimension::Interface)
        {
            return Err(format!(
                "missing interface dependency for exact indexed call {owner} -> {target}"
            ));
        }
    }
    Ok(())
}
/// Read a manifest only if it is bound to the current facts/configuration.
/// None means no published manifest. Stale is an error, never current data.

/// Internal callers must already hold a Store::read_snapshot transaction.
pub(crate) fn current_in_snapshot(s:&Store)->Result<Option<Snapshot>>{
    let Some(snap)=load(&s.conn)? else{return Ok(None)};
    if snap.generation!=s.generation()? || snap.config_sha256!=config(&s.conn)? || snap.facts_sha256!=fact_digest(&s.conn)?{
        return Err("dependency manifest stale; republish after analysis".into());
    }
    check_inventory(&snap.manifest,&inventory(&s.conn,snap.generation)?)?;
    check_known_calls(&s.conn,&snap.manifest)?;
    Ok(Some(snap))
}
pub fn current(store:&Store)->Result<Option<Snapshot>>{
    store.read_snapshot(|s|{
        let Some(snap)=load(&s.conn)? else{return Ok(None)};
        if snap.generation!=s.generation()? || snap.config_sha256!=config(&s.conn)? || snap.facts_sha256!=fact_digest(&s.conn)?{
            return Err("dependency manifest stale; republish after analysis".into());
        }
        check_inventory(&snap.manifest,&inventory(&s.conn,snap.generation)?)?;
        check_known_calls(&s.conn,&snap.manifest)?;
        Ok(Some(snap))
    })

}
/// Publish a complete compiler-issued manifest for an already committed fact
/// generation. The caller supplies exact configuration digest and asserted
/// reanalysis receipts. A new/changed unit requires all its functions to
/// have receipts even when their fingerprints did not change.

pub fn publish(store:&mut Store,expected:i64,config_sha256:&str,facts_sha256:&str,new:&Manifest,reanalyzed:&BTreeSet<String>)->Result<Publication>{
    let tx=store.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let sample = crate::scan_admission::WriteSample::begin(&tx);
    let result=publish_in_tx(&tx,expected,config_sha256,facts_sha256,new,reanalyzed)?;
    crate::scan_admission::WriteSample::commit(sample, tx)?.observe(store);
    Ok(result)
}
fn publish_in_tx(tx:&rusqlite::Transaction<'_>,expected:i64,config_sha256:&str,facts_sha256:&str,new:&Manifest,reanalyzed:&BTreeSet<String>)->Result<Publication>{
    dependencies::validate(new)?;
    let generation:String=tx.query_row("SELECT value FROM meta WHERE key='generation'",[],|r|r.get(0)).map_err(err)?;
    if Store::parse_generation(&generation)?!=expected || config(&tx)?!=config_sha256 || fact_digest(&tx)?!=facts_sha256{
        return Err("facts/configuration changed; retry".into());
    }
    let inv=inventory(&tx,expected)?;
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
    if old
        .as_ref()
        .is_some_and(|s| s.generation == expected && s.config_sha256 == config_sha256)
        && !changed.is_empty()
    {
        return Err("divergent manifest for current fact generation".into());
    }
    // Remove outgoing dependencies only for changed owners, then removed
    // declarations. Deferred target FK allows cycles and atomic replacement.
    for id in &changed {
        tx.execute("DELETE FROM dep_consumed_v1 WHERE owner=?1", [id])
            .map_err(err)?;
    }
    let mut removed = 0;
    let mut rewritten = 0;
    for id in &changed {
        match new.get(id) {
            None => {
                removed += tx
                    .execute("DELETE FROM dep_declaration_v1 WHERE id=?1", [id])
                    .map_err(err)?;
            }
            Some(e) => {
                let f = &e.fingerprints;
                tx.execute("INSERT INTO dep_declaration_v1(id,interface_sha256,implementation_sha256,analysis_sha256) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET interface_sha256=excluded.interface_sha256,implementation_sha256=excluded.implementation_sha256,analysis_sha256=excluded.analysis_sha256",
                    params![id,f.interface,f.implementation,f.analysis]).map_err(err)?;
                rewritten += 1;
            }
        }
    }
    for id in &changed {
        if let Some(e) = new.get(id) {
            for dep in &e.dependencies {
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
    let sample = crate::scan_admission::WriteSample::begin(&tx);
    let prior:Option<String>=tx.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'",[],|r|r.get(0)).optional().map_err(err)?;
    let prior=prior.map(|v|crate::update::hex_sha256(v.as_bytes()));
    if prior.as_deref()!=change.base_config_sha256{return Err("base compiler configuration changed; retry".into());}
    if fact_digest(&tx)?!=change.base_facts_sha256{return Err("base fact inventory changed; retry".into());}
    let (fact_rows,removed_units,generation)=crate::ingest::apply_refresh_in_tx(
        &tx,change.base_generation,change.units,change.removed,Some(change.identity))?;
    let cfg=crate::update::hex_sha256(change.identity.as_bytes());
    let manifest=publish_in_tx(&tx,generation,&cfg,change.final_facts_sha256,change.manifest,change.reanalyzed)?;
    crate::scan_admission::WriteSample::commit(sample, tx)?.observe(store);
    Ok(CombinedPublication{fact_rows,removed_units,manifest})
}

#[cfg(test)]
fn publish_test(store:&mut Store,g:i64,config:&str,m:&Manifest,changed:&BTreeSet<String>)->Result<Publication>{
    let digest=fact_digest(&store.conn)?;
    publish(store,g,config,&digest,m,changed)
}
#[cfg(test)]
mod canonical_manifest_generation_regressions {
    use super::*;

    #[test]
    fn manifest_publication_rejects_noncanonical_generation_before_mutation() {
        let mut store = Store::open_memory().unwrap();
        let identity = "test-config";
        let digest = crate::update::hex_sha256(identity.as_bytes());
        store.conn.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1',?1)", [identity]).unwrap();
        for (raw, expected) in [("01", 1), ("+1", 1), ("-0", 0), ("-1", -1)] {
            store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [raw]).unwrap();
            let error = publish_test(&mut store, expected, &digest, &Manifest::new(), &BTreeSet::new()).err().expect("must reject");
            assert_eq!(error, "invalid canonical index generation", "{raw}");
            let count: i64 = store.conn.query_row("SELECT COUNT(*) FROM dep_snapshot_v1", [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0);
            let persisted: String = store.conn.query_row("SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)).unwrap();
            assert_eq!(persisted, raw);
        }
        store.conn.execute("UPDATE meta SET value='1' WHERE key='generation'", []).unwrap();
        let p = publish_test(&mut store, 1, &digest, &Manifest::new(), &BTreeSet::new()).unwrap();
        assert_eq!(p.generation, 1);
        assert_eq!(current(&store).unwrap().unwrap().generation, 1);
        assert!(publish_test(&mut store, 0, &digest, &Manifest::new(), &BTreeSet::new()).is_err());
    }
}


#[cfg(test)]
mod persisted_inventory_generation_regressions {
    use super::*;

    fn seeded() -> Store {
        let mut store = Store::open_memory().unwrap();
        let unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        crate::ingest::replace_unit(&mut store, &unit, None, 0, 0).unwrap();
        store
    }

    fn functionless_store() -> Store {
        let mut store = Store::open_memory().unwrap();
        let mut unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        unit.path = "empty.atto".into();
        unit.sha256 = crate::update::hex_sha256(b"");
        unit.lines = 0;
        unit.records.clear();
        crate::ingest::replace_unit(&mut store, &unit, Some(""), 0, 0).unwrap();
        store
    }

    #[test]
    fn generation_bounds_cover_units_with_no_functions() {
        let mut store = functionless_store();
        let identity = "test-config";
        let digest = crate::update::hex_sha256(identity.as_bytes());
        store.conn.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1',?1)", [identity]).unwrap();
        publish_test(&mut store, 1, &digest, &Manifest::new(), &BTreeSet::new()).unwrap();
        assert!(current(&store).unwrap().is_some());
        for value in [
            rusqlite::types::Value::Integer(-1),
            rusqlite::types::Value::Integer(2),
            rusqlite::types::Value::Integer(i64::MAX),
            rusqlite::types::Value::Real(1.5),
            rusqlite::types::Value::Text("bad".into()),
            rusqlite::types::Value::Blob(vec![49]),
        ] {
            store.conn.execute("UPDATE units SET generation=?1", [value]).unwrap();
            assert_eq!(current(&store).unwrap_err(), "invalid indexed unit generation");
            assert_eq!(publish_test(&mut store, 1, &digest, &Manifest::new(), &BTreeSet::new()).unwrap_err(), "invalid indexed unit generation");
            let persisted: i64 = store.conn.query_row("SELECT fact_generation FROM dep_snapshot_v1", [], |r| r.get(0)).unwrap();
            assert_eq!(persisted, 1);
        }
        store.conn.execute("UPDATE units SET generation=1", []).unwrap();
        assert!(current(&store).unwrap().is_some());
    }

    #[test]
    fn orphan_function_is_not_silently_omitted() {
        let store = seeded();
        store.conn.execute_batch("PRAGMA foreign_keys=OFF; UPDATE functions SET unit_id=-1; PRAGMA foreign_keys=ON;").unwrap();
        let count: i64 = store.conn.query_row("SELECT COUNT(*) FROM functions", [], |r| r.get(0)).unwrap();
        assert!(count > 0);
        assert_eq!(inventory(&store.conn, 1).unwrap_err(), "orphan indexed function");
    }

    #[test]
    fn receipt_shape_and_completeness_checked_for_functionless_unit() {
        let mut store = functionless_store();
        let identity = "test-config";
        let digest = crate::update::hex_sha256(identity.as_bytes());
        store.conn.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1',?1)", [identity]).unwrap();
        publish_test(&mut store, 1, &digest, &Manifest::new(), &BTreeSet::new()).unwrap();
        let original: String = store.conn.query_row("SELECT fact_sha256 FROM unit_fact_receipts", [], |r| r.get(0)).unwrap();
        let pinned = fact_digest(&store.conn).unwrap();
        for invalid in [
            rusqlite::types::Value::Text("A".repeat(64)),
            rusqlite::types::Value::Text("g".repeat(64)),
            rusqlite::types::Value::Text("a".repeat(63)),
            rusqlite::types::Value::Text(format!("{}\0", "a".repeat(63))),
            rusqlite::types::Value::Text("é".repeat(32)),
            rusqlite::types::Value::Blob(vec![b'a'; 64]),
        ] {
            store.conn.execute("UPDATE unit_fact_receipts SET fact_sha256=?1", [invalid]).unwrap();
            assert!(current(&store).is_err());
            assert!(publish(&mut store, 1, &digest, &pinned, &Manifest::new(), &BTreeSet::new()).is_err());
            assert_eq!(inventory(&store.conn, 1).unwrap_err(), "missing or invalid unit fact receipt");
        }
        store.conn.execute("DELETE FROM unit_fact_receipts", []).unwrap();
        assert!(current(&store).is_err());
        assert!(publish(&mut store, 1, &digest, &pinned, &Manifest::new(), &BTreeSet::new()).is_err());
            assert_eq!(inventory(&store.conn, 1).unwrap_err(), "missing or invalid unit fact receipt");
        store.conn.execute("INSERT INTO unit_fact_receipts SELECT id,?1 FROM units", [&original]).unwrap();
        assert!(current(&store).unwrap().is_some());
        assert_eq!(store.generation().unwrap(), 1);
    }

    #[test]
    fn orphan_fact_receipt_rejected() {
        let store = functionless_store();
        store.conn.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        store.conn.execute("INSERT INTO unit_fact_receipts VALUES(-1,?1)", ["a".repeat(64)]).unwrap();
        store.conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        assert_eq!(inventory(&store.conn, 1).unwrap_err(), "orphan unit fact receipt");
    }


    #[test]
    fn function_keys_must_match_their_persisted_unit() {
        let mut store = seeded();
        assert!(inventory(&store.conn, 1).is_ok());
        for bad in ["other.atto::f/0", "src/pay.atto::", "src/pay.atto::x::f/0"] {
            let tx = store.conn.transaction().unwrap();
            let changed = tx.execute(
                "UPDATE functions SET key=?1 WHERE key='src/pay.atto::calculate_tax/1'", [bad]
            ).unwrap();
            assert_eq!(changed, 1);
            assert!(inventory(&tx, 1).is_err());
            tx.rollback().unwrap();
        }
        assert!(inventory(&store.conn, 1).is_ok());
    }

    #[test]
    fn every_function_owned_fact_table_rejects_foreign_or_missing_owner() {
        let mut store = Store::open_memory().unwrap();
        let mut unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        // Exercise tables not necessarily emitted by the original fixture.
        unit.records.push(serde_json::json!({
            "kind":"field_ref","fn":"calculate_tax/1","field":"field:Counter.total",
            "access":"read","line":2,"col":3
        }));
        unit.records.push(serde_json::json!({
            "kind":"site","fn":"calculate_tax/1","id":"calculate_tax/1/site/999",
            "line":2,"col":3
        }));
        crate::ingest::replace_unit(&mut store,&unit,None,0,0).unwrap();
        unit.path="other.atto".into();
        crate::ingest::replace_unit(&mut store,&unit,None,0,0).unwrap();
        assert!(inventory(&store.conn,2).is_ok());
        for table in ["bindings","refs","field_refs","calls","flows","guards","sites","site_keys"] {
            for owner in ["other.atto::calculate_tax/1","missing.atto::f/0"] {
                let tx=store.conn.transaction().unwrap();
                let changed=tx.execute(
                    &format!("UPDATE {table} SET fn=?1 WHERE unit_id=(SELECT id FROM units WHERE path='src/pay.atto')"),
                    [owner]
                ).unwrap();
                assert!(changed>0,"fixture must cover {table}");
                assert_eq!(inventory(&tx,2).unwrap_err(),format!("invalid function ownership in {table}"));
                tx.rollback().unwrap();
            }
        }
        assert!(inventory(&store.conn,2).is_ok());
    }


    #[test]
    fn corrupt_snapshot_metadata_cannot_be_ignored_or_replaced() {
        let mut store=functionless_store();
        let identity="test-config";
        let digest=crate::update::hex_sha256(identity.as_bytes());
        store.conn.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1',?1)",[identity]).unwrap();
        publish_test(&mut store,1,&digest,&Manifest::new(),&BTreeSet::new()).unwrap();
        store.conn.execute_batch("PRAGMA ignore_check_constraints=ON;").unwrap();
        for mutation in [
            "UPDATE dep_snapshot_v1 SET facts_sha256='bad'",
            "UPDATE dep_snapshot_v1 SET singleton=2",
            "INSERT INTO dep_snapshot_v1 SELECT 2,fact_generation,config_sha256,facts_sha256 FROM dep_snapshot_v1",
            "UPDATE dep_snapshot_v1 SET fact_generation=-1",
            "UPDATE dep_snapshot_v1 SET fact_generation=0.5",
            "UPDATE dep_snapshot_v1 SET fact_generation='bad'",
            "UPDATE dep_snapshot_v1 SET config_sha256='bad'",
            "UPDATE dep_snapshot_v1 SET config_sha256=upper(config_sha256)",
        ] {
            store.conn.execute_batch("SAVEPOINT corrupt;").unwrap();
            store.conn.execute_batch(mutation).unwrap();
            assert!(load(&store.conn).is_err(),"{mutation}");
            store.conn.execute_batch("ROLLBACK TO corrupt; RELEASE corrupt;").unwrap();
        }
        // Test public operations outside an enclosing transaction.
        store.conn.execute_batch("UPDATE dep_snapshot_v1 SET singleton=2;").unwrap();
        assert!(current(&store).is_err());
        assert!(publish_test(&mut store,1,&digest,&Manifest::new(),&BTreeSet::new()).is_err());
        let singleton:i64=store.conn.query_row("SELECT singleton FROM dep_snapshot_v1",[],|r|r.get(0)).unwrap();
        assert_eq!(singleton,2);
        store.conn.execute_batch("UPDATE dep_snapshot_v1 SET singleton=1; PRAGMA ignore_check_constraints=OFF;").unwrap();
        assert!(current(&store).unwrap().is_some());
    }

    #[test]
    fn invalid_functionless_unit_path_rejected() {
        let store=functionless_store();
        for path in ["", "../escape.atto", "a//b.atto", "a::b.atto", "a\\b.atto"] {
            store.conn.execute("UPDATE units SET path=?1",[path]).unwrap();
            assert!(inventory(&store.conn,1).is_err(),"{path}");
        }
        store.conn.execute("UPDATE units SET path='empty.atto'",[]).unwrap();
        assert!(inventory(&store.conn,1).is_ok());
    }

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
    store.with_query_budget(||store.read_snapshot(|s|{
        let (static_id,static_manifest,_,_)=crate::coverage::pr_snapshot_read(&s.conn)?;
        let snap=current_in_snapshot(s)?.ok_or("no published dependency manifest")?;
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
    }))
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
