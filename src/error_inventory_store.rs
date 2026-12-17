//! Persist a partial, source-bound call inventory alongside committed facts.
//! No proof authority, compiler attestation, or linked-package support.
use crate::{err, Result, store::Store, error_call_sidecar::CallInventory, error_site_sidecar::Profile};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

#[derive(Clone, Debug, PartialEq, Eq)]
struct FactBinding {
    unit_id: i64,
    generation: i64,
    unit_generation: i64,
    fact_sha256: String,
    refresh_identity: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Publication {
    pub generation: i64,
    pub graph_sha256: String,
    pub changed: bool,
}
#[derive(Clone, Debug)]
pub struct StoredInventory {
    pub generation: i64,
    pub graph: CallInventory,
}
struct Saved {
    binding: FactBinding,
    profile: String,
    graph_sha256: String,
    sites: Vec<u8>,
    calls: Vec<u8>,
}
fn label(profile: Profile) -> &'static str {
    match profile { Profile::Strict => "STRICT", Profile::Compatibility => "COMPATIBILITY" }
}
fn bind(db: &Connection, unit: &str, expected: i64) -> Result<(FactBinding, String)> {
    crate::facts::validate_unit_path(unit)?;
    let generation: String = db.query_row("SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)).map_err(err)?;
    // Compare the canonical decimal spelling, not merely its parsed number.
    // A malformed generation must never bind an otherwise valid evidence row.
    if expected < 0 || generation != expected.to_string() {
        return Err("invalid or changed fact generation; retry".into());
    }
    let refresh_identity: Option<String> = db.query_row(
        "SELECT value FROM meta WHERE key='refresh_identity_v1'", [], |r| r.get(0)
    ).optional().map_err(err)?;
    // Read source only within the same snapshot and bound its byte length.
    let row: Option<(i64, i64, String, String, String)> = db.query_row(
        "SELECT u.id,u.generation,r.fact_sha256,u.sha256,u.source
         FROM units u JOIN unit_fact_receipts r ON r.unit_id=u.id
         WHERE u.path=?1 AND u.outcome='accepted' AND u.diagnostic IS NULL
           AND u.source IS NOT NULL AND length(CAST(u.source AS BLOB))<=1048576",
        [unit], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))
    ).optional().map_err(err)?;
    let (unit_id, unit_generation, fact_sha256, source_hash, source) =
        row.ok_or("accepted stored source and fact receipt required")?;
    if fact_sha256.len() != 64 || !fact_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || unit_generation < 0 || unit_generation > expected
        || crate::update::hex_sha256(source.as_bytes()) != source_hash {
        return Err("invalid stored source or unit generation".into());
    }
    Ok((FactBinding { unit_id, generation: expected, unit_generation, fact_sha256, refresh_identity }, source))
}
fn saved(db: &Connection, unit_id: i64) -> Result<Option<Saved>> {
    // Bound reads independently of DDL checks in case an old/corrupt store is opened.
    db.query_row(
        "SELECT fact_generation,unit_generation,fact_sha256,refresh_identity,profile,graph_sha256,
          CASE WHEN length(sites_wire)<=3145728 THEN sites_wire ELSE NULL END,
          CASE WHEN length(calls_wire)<=524288 THEN calls_wire ELSE NULL END
         FROM error_inventory_v1 WHERE unit_id=?1",
        [unit_id], |r| Ok(Saved {
            binding: FactBinding { unit_id, generation:r.get(0)?, unit_generation:r.get(1)?,
                fact_sha256:r.get(2)?, refresh_identity:r.get(3)? },
            profile:r.get(4)?,graph_sha256:r.get(5)?,sites:r.get(6)?,calls:r.get(7)?,
        })
    ).optional().map_err(err)
}
/// Publish separately from facts; the facts generation does not change.
/// CAS on the current graph protects concurrent publishers. Stale attachments
/// from earlier fact/configuration snapshots count as absent and must be rebuilt.
pub fn publish(store: &mut Store, unit: &str, profile: Profile, expected_generation: i64,
               expected_prior_graph: Option<&str>, sites: &[u8], calls: &[u8]) -> Result<Publication> {
    let tx = store.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let (binding, source) = bind(&tx, unit, expected_generation)?;
    let graph = CallInventory::decode(sites, calls, source.as_bytes(), unit, profile)?;
    let graph_sha256 = graph.graph_sha256().to_owned();
    let prior = saved(&tx, binding.unit_id)?;
    let current = prior.as_ref().filter(|p| p.binding == binding);
    if current.map(|p| p.graph_sha256.as_str()) != expected_prior_graph {
        return Err("error inventory changed; retry".into());
    }
    if let Some(old) = current {
        if old.graph_sha256 == graph_sha256 {
            if old.profile != label(profile) || old.sites.as_slice() != sites || old.calls.as_slice() != calls {
                return Err("divergent bytes under the same graph identity".into());
            }
            tx.commit().map_err(err)?;
            return Ok(Publication { generation: expected_generation, graph_sha256, changed: false });
        }
    }
    tx.execute(
        "INSERT INTO error_inventory_v1(unit_id,fact_generation,unit_generation,fact_sha256,refresh_identity,profile,graph_sha256,sites_wire,calls_wire)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(unit_id) DO UPDATE SET fact_generation=excluded.fact_generation,
           unit_generation=excluded.unit_generation,fact_sha256=excluded.fact_sha256,
           refresh_identity=excluded.refresh_identity,profile=excluded.profile,graph_sha256=excluded.graph_sha256,
           sites_wire=excluded.sites_wire,calls_wire=excluded.calls_wire",
        params![binding.unit_id,binding.generation,binding.unit_generation,binding.fact_sha256,
                binding.refresh_identity,label(profile),graph_sha256,sites,calls]
    ).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(Publication { generation: expected_generation, graph_sha256, changed: true })
}
/// Read an attachment within one database snapshot; independently decode
/// both streams again. No missing/stale record becomes a complete inventory.
pub fn current(store: &Store, unit: &str, profile: Profile, expected_generation: i64)
    -> Result<Option<StoredInventory>> {
    store.read_snapshot(|s| {
        let (binding, source) = bind(&s.conn, unit, expected_generation)?;
        let Some(row) = saved(&s.conn, binding.unit_id)? else { return Ok(None); };
        if row.binding != binding || row.profile != label(profile) {
            return Err("stale error inventory or profile; republish".into());
        }
        let graph = CallInventory::decode(&row.sites, &row.calls, source.as_bytes(), unit, profile)?;
        if graph.graph_sha256() != row.graph_sha256 {
            return Err("stored graph digest mismatch".into());
        }
        Ok(Some(StoredInventory { generation: expected_generation, graph }))
    })
}


/// Read-only admission against the live fact receipt and lexical graph in one
/// SQLite snapshot. The caller supplies independently selected guest bytes
/// and checked function ordinal. No persistent attachment, graph incarnation,
/// source correspondence, producer authentication or runtime identity claim.
pub fn admit_checked_census(store:&Store,unit:&str,profile:Profile,expected_generation:i64,
    expected_graph:&str,guest:&[u8],function_index:u32,wire:&[u8])->Result<serde_json::Value>{
    admit_checked_census_inner(store,unit,profile,expected_generation,expected_graph,guest,function_index,wire,None)
}

/// Database-local read fence, not an authenticated receipt. Database restores
/// and copies may preserve instance identity and epoch; no anti-rollback claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryPin {
    pub instance: String,
    pub epoch: i64,
    pub generation: i64,
    pub unit: String,
    pub profile: Profile,
    pub graph_sha256: String,
}
fn fence(db:&Connection,binding:&FactBinding,unit:&str,profile:Profile,graph:&str)->Result<InventoryPin>{
    let row:Option<(String,i64)>=db.query_row(
        "SELECT c.instance,f.epoch FROM error_inventory_clock_v1 c CROSS JOIN error_inventory_fence_v1 f
         WHERE c.singleton=1 AND f.unit_id=?1 AND f.epoch>=0 AND f.epoch<=c.last_epoch
           AND typeof(f.epoch)='integer' AND typeof(c.last_epoch)='integer'",
        [binding.unit_id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    let (instance,epoch)=row.ok_or("missing or invalid inventory incarnation")?;
    if !crate::checked_census::hex(&instance,32){return Err("invalid inventory instance".into());}
    Ok(InventoryPin{instance,epoch,generation:binding.generation,unit:unit.to_owned(),profile,
        graph_sha256:graph.to_owned()})
}
/// Capture a validated current pin within one read transaction.
pub fn current_pin(store:&Store,unit:&str,profile:Profile,generation:i64)->Result<InventoryPin>{
    store.read_snapshot(|s|{
        let (binding,source)=bind(&s.conn,unit,generation)?;
        let row=saved(&s.conn,binding.unit_id)?.ok_or("missing lexical inventory")?;
        if row.binding!=binding||row.profile!=label(profile){return Err("stale inventory".into());}
        let graph=CallInventory::decode(&row.sites,&row.calls,source.as_bytes(),unit,profile)?;
        if graph.graph_sha256()!=row.graph_sha256{return Err("stored graph digest mismatch".into());}
        fence(&s.conn,&binding,unit,profile,&row.graph_sha256)
    })
}
/// Require an independently captured pin; check it in the SAME read snapshot
/// as the facts, graph and wire. This does not persist or authenticate evidence.
pub fn admit_checked_census_fenced(store:&Store,pin:&InventoryPin,guest:&[u8],
    function_index:u32,wire:&[u8])->Result<serde_json::Value>{
    admit_checked_census_inner(store,&pin.unit,pin.profile,pin.generation,
        &pin.graph_sha256,guest,function_index,wire,Some(pin))
}

fn admit_checked_census_inner(store:&Store,unit:&str,profile:Profile,expected_generation:i64,
    expected_graph:&str,guest:&[u8],function_index:u32,wire:&[u8],expected_fence:Option<&InventoryPin>)->Result<serde_json::Value>{
    store.read_snapshot(|s| {
        decode_census_in_snapshot(&s.conn,unit,profile,expected_generation,expected_graph,
            guest,function_index,wire,expected_fence).map(|(_,value)|value)
    })
}

fn decode_census_in_snapshot(db:&Connection,unit:&str,profile:Profile,expected_generation:i64,
    expected_graph:&str,guest:&[u8],function_index:u32,wire:&[u8],expected_fence:Option<&InventoryPin>)
    ->Result<(i64,serde_json::Value)>{
    if guest.len()>64*1024*1024||wire.len()>1048576||!crate::checked_census::hex(expected_graph,64){
        return Err("census input budget or graph pin".into());
    }
        let (binding,source)=bind(db,unit,expected_generation)?;
        let row=saved(db,binding.unit_id)?.ok_or("missing lexical inventory")?;
        if row.binding!=binding||row.profile!=label(profile)||row.graph_sha256!=expected_graph{
            return Err("stale census parent graph".into());
        }
        let graph=CallInventory::decode(&row.sites,&row.calls,source.as_bytes(),unit,profile)?;
        if graph.graph_sha256()!=expected_graph{return Err("corrupt census parent graph".into());}
        if let Some(expected)=expected_fence{
            if &fence(db,&binding,unit,profile,expected_graph)?!=expected{
                return Err("stale inventory incarnation".into());
            }
        }
        let compiler:Option<String>=db.query_row("SELECT compiler_git_sha FROM units WHERE id=?1",
            [binding.unit_id],|r|r.get(0)).map_err(err)?;
        let compiler=compiler.filter(|c|crate::checked_census::hex(c,40)).ok_or("exact compiler SHA required")?;
        let pin=serde_json::json!({"producer":"RUST_CHECKED_CENSUS_V1","compiler":compiler,
            "source":crate::update::hex_sha256(source.as_bytes()),"guest":crate::update::hex_sha256(guest),
            "graph":expected_graph,"generation":expected_generation.to_string(),"unit":unit,
            "profile":label(profile),"function_index":function_index});
        Ok((binding.unit_id,crate::checked_census::decode(wire,&pin)?))
}

struct CensusRow {
    instance:String, epoch:i64, revision:i64, function_index:i64,
    guest_sha256:String, wire:Vec<u8>,
}
fn census_row(db:&Connection,unit_id:i64,function_index:u32)->Result<Option<CensusRow>>{
    db.query_row("SELECT instance,epoch,revision,function_index,guest_sha256,
        CASE WHEN typeof(wire)='blob' AND length(wire) BETWEEN 1 AND 1048576 THEN wire ELSE NULL END
        FROM checked_census_publication_v2 WHERE unit_id=?1 AND function_index=?2",params![unit_id,i64::from(function_index)],|r|Ok(CensusRow{
        instance:r.get(0)?,epoch:r.get(1)?,revision:r.get(2)?,function_index:r.get(3)?,
        guest_sha256:r.get(4)?,wire:r.get(5)?
    })).optional().map_err(err)
}
fn check_census_row(row:&CensusRow,pin:&InventoryPin)->Result<()>{
    if row.instance!=pin.instance||row.epoch!=pin.epoch||row.revision<=0
        || !(0..=u32::MAX as i64).contains(&row.function_index)
        || !crate::checked_census::hex(&row.guest_sha256,64){
        return Err("invalid stored census binding".into());
    }
    Ok(())
}
/// Up to 64 independent diagnostic function slots per unit. Revision zero denotes
/// absence within the exact incarnation and function. No slot eviction. Validation and CAS are serialized in one write
/// transaction. Caller independently selects guest bytes and function ordinal.
pub fn publish_checked_census(store:&mut Store,pin:&InventoryPin,expected_revision:i64,
    guest:&[u8],function_index:u32,wire:&[u8])->Result<i64>{
    if expected_revision<0{return Err("invalid census revision".into());}
    let tx=store.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let (uid,_)=decode_census_in_snapshot(&tx,&pin.unit,pin.profile,pin.generation,&pin.graph_sha256,
        guest,function_index,wire,Some(pin))?;
    let prior=census_row(&tx,uid,function_index)?;
    if let Some(row)=&prior{check_census_row(row,pin)?;}
    if prior.as_ref().map_or(0,|r|r.revision)!=expected_revision{return Err("census revision changed".into());}
    let revision=expected_revision.checked_add(1).ok_or("census revision exhausted")?;
    let digest=crate::update::hex_sha256(guest);
    tx.execute("INSERT INTO checked_census_publication_v2(unit_id,instance,epoch,revision,function_index,guest_sha256,wire)
        VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(unit_id,function_index) DO UPDATE SET
        instance=excluded.instance,epoch=excluded.epoch,revision=excluded.revision,
        guest_sha256=excluded.guest_sha256,wire=excluded.wire",
        params![uid,pin.instance,pin.epoch,revision,i64::from(function_index),digest,wire]).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(revision)
}
/// Read exact revision, revalidating stored bytes and the live parent in
/// one snapshot. Missing is not a complete census. No proof promotion.
pub fn read_checked_census(store:&Store,pin:&InventoryPin,revision:i64,
    guest:&[u8],function_index:u32)->Result<serde_json::Value>{
    if revision<=0||guest.len()>64*1024*1024{return Err("invalid census read budget or revision".into());}
    store.read_snapshot(|s|{
        let (binding,_)=bind(&s.conn,&pin.unit,pin.generation)?;
        let row=census_row(&s.conn,binding.unit_id,function_index)?.ok_or("missing census publication")?;
        check_census_row(&row,pin)?;
        if row.revision!=revision||row.function_index!=i64::from(function_index)
            ||row.guest_sha256!=crate::update::hex_sha256(guest){
            return Err("census revision or guest changed".into());
        }
        decode_census_in_snapshot(&s.conn,&pin.unit,pin.profile,pin.generation,&pin.graph_sha256,
            guest,function_index,&row.wire,Some(pin)).map(|(_,value)|value)
    })
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::{facts::Unit, ingest::replace_unit};
    const UNIT: &str = "src/calls.atto";
    const SOURCE: &str = "fixture\n";
    const SITES: &[u8] = include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv");
    const CALLS: &[u8] = include_bytes!("../tests/fixtures/error-calls-v1.tsv");
    const PROFILE: Profile = Profile::Compatibility;
    fn facts(path: &str, source: &str) -> Unit {
        Unit { path:path.into(),sha256:crate::update::hex_sha256(source.as_bytes()),
            compiler:"test".into(),compiler_version:"1".into(),compiler_git_sha:None,
            outcome:"accepted".into(),diagnostic:None,lines:1,records:Vec::new() }
    }
    fn setup() -> Store {
        let mut s=Store::open_memory().unwrap();
        replace_unit(&mut s,&facts(UNIT,SOURCE),Some(SOURCE),8,0).unwrap();
        s
    }
    fn attach(s:&mut Store, generation:i64) -> Publication {
        publish(s,UNIT,PROFILE,generation,None,SITES,CALLS).unwrap()
    }
    #[test]
    fn checked_census_is_bound_to_current_stored_source_and_guest(){
        let mut s=Store::open_memory().unwrap();
        let mut f=facts(UNIT,SOURCE);f.compiler_git_sha=Some("a".repeat(40));
        replace_unit(&mut s,&f,Some(SOURCE),8,0).unwrap();
        let g=s.generation().unwrap();let p=attach(&mut s,g);
        let guest=b"independent guest fixture";
        let wire=format!("{{\"pin\":{{\"producer\":\"RUST_CHECKED_CENSUS_V1\",\"compiler\":\"{}\",\"source\":\"{}\",\"guest\":\"{}\",\"graph\":\"{}\",\"generation\":\"{}\",\"unit\":\"{}\",\"profile\":\"COMPATIBILITY\",\"function_index\":0}},\"nodes\":[{{\"kind\":\"RETURN\",\"targets\":[]}}],\"catches\":[],\"events\":[],\"opaque_regions\":0}}",
            "a".repeat(40),crate::update::hex_sha256(SOURCE.as_bytes()),crate::update::hex_sha256(guest),p.graph_sha256,g,UNIT);
        let r=admit_checked_census(&s,UNIT,PROFILE,g,&p.graph_sha256,guest,0,wire.as_bytes()).unwrap();
        assert_eq!(r["proof_available"],false);
        assert!(admit_checked_census(&s,UNIT,PROFILE,g,&p.graph_sha256,b"wrong",0,wire.as_bytes()).is_err());
        assert!(admit_checked_census(&s,UNIT,PROFILE,g,&p.graph_sha256,guest,1,wire.as_bytes()).is_err());
        let old=current_pin(&s,UNIT,PROFILE,g).unwrap();
        assert_eq!(publish_checked_census(&mut s,&old,0,guest,0,wire.as_bytes()).unwrap(),1);
        assert!(publish_checked_census(&mut s,&old,0,guest,0,wire.as_bytes()).is_err());
        assert_eq!(read_checked_census(&s,&old,1,guest,0).unwrap()["proof_available"],false);
        assert!(publish_checked_census(&mut s,&old,1,guest,0,b"bad").is_err());
        assert!(read_checked_census(&s,&old,1,guest,0).is_ok());
        let one=wire.replace("\"function_index\":0","\"function_index\":1");
        assert_eq!(publish_checked_census(&mut s,&old,0,guest,1,one.as_bytes()).unwrap(),1);
        assert_eq!(publish_checked_census(&mut s,&old,1,guest,1,one.as_bytes()).unwrap(),2);
        assert!(read_checked_census(&s,&old,1,guest,0).is_ok());
        assert!(read_checked_census(&s,&old,1,guest,1).is_err());
        assert!(read_checked_census(&s,&old,2,guest,1).is_ok());
        for function_index in 2..64u32{
            let w=wire.replace("\"function_index\":0",&format!("\"function_index\":{function_index}"));
            assert_eq!(publish_checked_census(&mut s,&old,0,guest,function_index,w.as_bytes()).unwrap(),1);
        }
        let over=wire.replace("\"function_index\":0","\"function_index\":64");
        assert!(publish_checked_census(&mut s,&old,0,guest,64,over.as_bytes()).is_err());
        assert_eq!(publish_checked_census(&mut s,&old,2,guest,1,one.as_bytes()).unwrap(),3);
        assert!(admit_checked_census_fenced(&s,&old,guest,0,wire.as_bytes()).is_ok());
        let changed=std::str::from_utf8(CALLS).unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n","").replace("Z\t3","Z\t2");
        let b=publish(&mut s,UNIT,PROFILE,g,Some(&p.graph_sha256),SITES,changed.as_bytes()).unwrap();
        publish(&mut s,UNIT,PROFILE,g,Some(&b.graph_sha256),SITES,CALLS).unwrap();
        let fresh=current_pin(&s,UNIT,PROFILE,g).unwrap();
        assert_eq!(fresh.graph_sha256,old.graph_sha256);
        assert_ne!(fresh.epoch,old.epoch);
        assert!(read_checked_census(&s,&old,1,guest,0).is_err());
        assert!(read_checked_census(&s,&fresh,1,guest,0).is_err());
        assert!(read_checked_census(&s,&fresh,3,guest,1).is_err());
        assert!(publish_checked_census(&mut s,&old,0,guest,0,wire.as_bytes()).is_err());
        assert_eq!(publish_checked_census(&mut s,&fresh,0,guest,0,wire.as_bytes()).unwrap(),1);
        assert!(read_checked_census(&s,&fresh,1,guest,0).is_ok());
        assert!(admit_checked_census_fenced(&s,&old,guest,0,wire.as_bytes()).is_err());
        assert!(admit_checked_census_fenced(&s,&fresh,guest,0,wire.as_bytes()).is_ok());
        // A fresh independently captured pin is required; the wire is not
        // itself an incarnation-bearing attestation. The legacy diagnostic
        // admission path deliberately remains digest-only.
        assert!(admit_checked_census(&s,UNIT,PROFILE,g,&p.graph_sha256,guest,0,wire.as_bytes()).is_ok());
        let mut foreign=fresh.clone();
        foreign.instance=if fresh.instance=="0".repeat(32){"1".repeat(32)}else{"0".repeat(32)};
        assert!(admit_checked_census_fenced(&s,&foreign,guest,0,wire.as_bytes()).is_err());
        replace_unit(&mut s,&facts("other.atto","other"),Some("other"),5,0).unwrap();
        assert!(admit_checked_census(&s,UNIT,PROFILE,g,&p.graph_sha256,guest,0,wire.as_bytes()).is_err());
    }
    #[test]
    fn incarnation_fence_distinguishes_same_graph_replacement(){
        let mut s=setup();
        let g=s.generation().unwrap();let a=attach(&mut s,g);
        let first=current_pin(&s,UNIT,PROFILE,g).unwrap();
        let changed=std::str::from_utf8(CALLS).unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n","").replace("Z\t3","Z\t2");
        let b=publish(&mut s,UNIT,PROFILE,g,Some(&a.graph_sha256),SITES,changed.as_bytes()).unwrap();
        let middle=current_pin(&s,UNIT,PROFILE,g).unwrap();
        assert_eq!(middle.epoch,first.epoch+1);
        publish(&mut s,UNIT,PROFILE,g,Some(&b.graph_sha256),SITES,CALLS).unwrap();
        let last=current_pin(&s,UNIT,PROFILE,g).unwrap();
        assert_eq!(last.graph_sha256,first.graph_sha256);
        assert_eq!(last.epoch,first.epoch+2);
        assert_ne!(first,last);
        assert!(!publish(&mut s,UNIT,PROFILE,g,Some(&last.graph_sha256),SITES,CALLS).unwrap().changed);
        assert_eq!(last,current_pin(&s,UNIT,PROFILE,g).unwrap());
        let mut other=setup();let og=other.generation().unwrap();attach(&mut other,og);
        assert_ne!(current_pin(&other,UNIT,PROFILE,og).unwrap().instance,last.instance);
        s.conn.execute("UPDATE error_inventory_clock_v1 SET last_epoch=?1",[i64::MAX]).unwrap();
        assert!(publish(&mut s,UNIT,PROFILE,g,Some(&last.graph_sha256),SITES,changed.as_bytes()).is_err());
        assert_eq!(current_pin(&s,UNIT,PROFILE,g).unwrap(),last);
    }
    #[test]
    fn atomic_publish_cas_and_readback() {
        let mut s=setup();
        let g=s.generation().unwrap();
        assert!(current(&s,UNIT,PROFILE,g).unwrap().is_none());
        let p=attach(&mut s,g);
        assert!(p.changed);
        assert_eq!(s.generation().unwrap(),g);
        let snapshot=current(&s,UNIT,PROFILE,g).unwrap().unwrap();
        assert_eq!(snapshot.graph.graph_sha256(),p.graph_sha256);
        assert!(!snapshot.graph.lexical().complete());
        assert!(!snapshot.graph.lexical().proof_available());
        assert!(publish(&mut s,UNIT,PROFILE,g,None,SITES,CALLS).is_err());
        assert!(!publish(&mut s,UNIT,PROFILE,g,Some(&p.graph_sha256),SITES,CALLS).unwrap().changed);
        assert!(publish(&mut s,UNIT,PROFILE,g,Some(&p.graph_sha256),SITES,b"bad").is_err());
        assert_eq!(current(&s,UNIT,PROFILE,g).unwrap().unwrap().graph.graph_sha256(),p.graph_sha256);
        assert!(current(&s,UNIT,Profile::Strict,g).is_err());
        let changed=std::str::from_utf8(CALLS).unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n","").replace("Z\t3","Z\t2");
        let next=publish(&mut s,UNIT,PROFILE,g,Some(&p.graph_sha256),SITES,changed.as_bytes()).unwrap();
        assert_ne!(next.graph_sha256,p.graph_sha256);
        assert!(publish(&mut s,UNIT,PROFILE,g,Some(&p.graph_sha256),SITES,CALLS).is_err());
        let snapshot=current(&s,UNIT,PROFILE,g).unwrap().unwrap();
        let root=snapshot.graph.lexical().sites()[0].key.clone();
        assert!(snapshot.graph.may_origins(&root,&p.graph_sha256).is_err());
    }
    #[test]
    fn noncanonical_generation_cannot_bind_or_publish_inventory() {
        let mut s=setup();
        let g=s.generation().unwrap();
        let p=attach(&mut s,g);
        let canonical=g.to_string();
        for malformed in [format!("0{g}"), format!("+{g}"), "-0".into(),
                          "-1".into(), "9223372036854775808".into(),
                          format!("{g} "), String::new()] {
            s.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [&malformed]).unwrap();
            assert!(current(&s,UNIT,PROFILE,g).is_err(), "{malformed:?}");
            assert!(publish(&mut s,UNIT,PROFILE,g,Some(&p.graph_sha256),SITES,CALLS).is_err());
            let actual: String=s.conn.query_row("SELECT graph_sha256 FROM error_inventory_v1",[],|r|r.get(0)).unwrap();
            assert_eq!(actual,p.graph_sha256);
        }
        s.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [&canonical]).unwrap();
        assert_eq!(current(&s,UNIT,PROFILE,g).unwrap().unwrap().graph.graph_sha256(),p.graph_sha256);
    }

    #[test]
    fn generation_change_and_cascade_invalidate() {
        let mut s=setup();
        let g=s.generation().unwrap();
        let p=attach(&mut s,g);
        replace_unit(&mut s,&facts("other.atto","other"),Some("other"),5,0).unwrap();
        let new=s.generation().unwrap();
        assert!(current(&s,UNIT,PROFILE,g).is_err());
        assert!(current(&s,UNIT,PROFILE,new).is_err());
        assert!(publish(&mut s,UNIT,PROFILE,new,Some(&p.graph_sha256),SITES,CALLS).is_err());
        attach(&mut s,new);
        replace_unit(&mut s,&facts(UNIT,"changed"),Some("changed"),7,0).unwrap();
        let new=s.generation().unwrap();
        assert!(current(&s,UNIT,PROFILE,new).unwrap().is_none());
        assert!(publish(&mut s,UNIT,PROFILE,new,None,SITES,CALLS).is_err());
        let count:i64=s.conn.query_row("SELECT count(*) FROM error_inventory_v1",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }
    #[test]
    fn corrupt_receipt_config_and_wire_never_read_as_current() {
        let mut s=setup();
        let g=s.generation().unwrap();
        attach(&mut s,g);
        s.conn.execute("UPDATE error_inventory_v1 SET graph_sha256=?1",["0".repeat(64)]).unwrap();
        assert!(current(&s,UNIT,PROFILE,g).is_err());
        s.conn.execute("DELETE FROM error_inventory_v1",[]).unwrap();
        attach(&mut s,g);
        s.conn.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1','changed')",[]).unwrap();
        assert!(current(&s,UNIT,PROFILE,g).is_err());
        attach(&mut s,g);
        s.conn.execute("UPDATE unit_fact_receipts SET fact_sha256=?1",["0".repeat(64)]).unwrap();
        assert!(current(&s,UNIT,PROFILE,g).is_err());
        attach(&mut s,g);
        s.conn.execute("UPDATE error_inventory_v1 SET calls_wire=?1",[b"bad".as_slice()]).unwrap();
        assert!(current(&s,UNIT,PROFILE,g).is_err());
        s.remove_units(&[UNIT.into()]).unwrap();
        let count:i64=s.conn.query_row("SELECT count(*) FROM error_inventory_v1",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }

    #[test]
    fn readonly_wal_snapshot_and_writer_cas() {
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let dir = Temp(std::env::temp_dir().join(format!("atto-error-inventory-{}-{}",
            std::process::id(), std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
        std::fs::create_dir(&dir.0).unwrap();
        let path = dir.0.join("index.sqlite");
        let mut writer = Store::open(&path).unwrap();
        replace_unit(&mut writer,&facts(UNIT,SOURCE),Some(SOURCE),8,0).unwrap();
        let generation=writer.generation().unwrap();
        let prior=attach(&mut writer,generation);
        // Reingestion of identical facts/source does not invalidate attachment.
        replace_unit(&mut writer,&facts(UNIT,SOURCE),Some(SOURCE),8,0).unwrap();
        assert_eq!(writer.generation().unwrap(),generation);
        let reader=Store::open_readonly(&path).unwrap();
        let tx=reader.conn.unchecked_transaction().unwrap();
        let (binding,_) = bind(&tx,UNIT,generation).unwrap();
        assert_eq!(saved(&tx,binding.unit_id).unwrap().unwrap().graph_sha256,prior.graph_sha256);
        let changed=std::str::from_utf8(CALLS).unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n","").replace("Z\t3","Z\t2");
        let next=publish(&mut writer,UNIT,PROFILE,generation,Some(&prior.graph_sha256),
                         SITES,changed.as_bytes()).unwrap();
        assert_ne!(prior.graph_sha256,next.graph_sha256);
        assert_eq!(saved(&tx,binding.unit_id).unwrap().unwrap().graph_sha256,prior.graph_sha256);
        tx.commit().unwrap();
        assert_eq!(current(&reader,UNIT,PROFILE,generation).unwrap().unwrap().graph.graph_sha256(),
                   next.graph_sha256);
        assert!(publish(&mut writer,UNIT,PROFILE,generation,Some(&prior.graph_sha256),SITES,CALLS).is_err());
        assert_eq!(current(&reader,UNIT,PROFILE,generation).unwrap().unwrap().graph.graph_sha256(),
                   next.graph_sha256);
    }

}
