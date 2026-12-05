use atto_index::{dependency_store::{current,publish},dependencies::{Manifest,Entry,Fingerprints,Dependency,Dimension},facts,ingest::{PreparedUnit,apply_refresh_with_identity},store::Store,update::hex_sha256};
use std::collections::BTreeSet;
fn fixture(name:&str,source:&str)->PreparedUnit{
    let unit=facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()).unwrap();
    let source=std::fs::read_to_string(format!("tests/fixtures/src/{source}")).unwrap();
    PreparedUnit{unit,size:source.len() as i64,source,mtime_ns:1}
}
fn manifest(s:&Store)->Manifest{
    let mut st=s.conn.prepare("SELECT key FROM functions").unwrap();
    let mut result=st.query_map([],|r|r.get::<_,String>(0)).unwrap().map(|r|{
        let id=r.unwrap();let f=Fingerprints::new(id.as_bytes(),b"body",b"analysis");
        (id,Entry{fingerprints:f,dependencies:BTreeSet::new()})
    }).collect::<Manifest>();
    add_known_calls(s,&mut result);
    result
}
fn add_known_calls(s:&Store,m:&mut Manifest){
    let mut st=s.conn.prepare("SELECT DISTINCT c.fn,c.callee FROM calls c JOIN functions f ON f.key=c.callee WHERE c.call_kind='call' AND c.certainty='EXACT'").unwrap();
    let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).unwrap();
    for row in rows{
        let (owner,target)=row.unwrap();
        let consumed=m[&target].fingerprints.interface.clone();
        m.get_mut(&owner).unwrap().dependencies.insert(Dependency{target,dimension:Dimension::Interface,consumed});
    }
}
#[test]
fn persistent_manifest_freshness_and_no_rewrites(){
    let mut s=Store::open_memory().unwrap();
    let cfg=hex_sha256(b"config");
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto"),fixture("actors.jsonl","actors.atto")],&[],Some("config")).unwrap();
    let mut m=manifest(&s);
    let target="src/pay.atto::calculate_tax/1";let owner="src/pay.atto::process/1";
    let consumed=m[target].fingerprints.interface.clone();
    m.get_mut(owner).unwrap().dependencies.insert(Dependency{target:target.into(),dimension:Dimension::Interface,consumed});
    let all=m.keys().cloned().collect();
    assert!(publish(&mut s,1,&cfg,&m,&BTreeSet::new()).is_err());
    assert_eq!(publish(&mut s,1,&cfg,&m,&all).unwrap().rewritten,m.len());
    assert_eq!(current(&s).unwrap().unwrap().manifest,m);
    s.conn.execute_batch("CREATE TRIGGER forbid_update BEFORE UPDATE ON dep_declaration_v1 BEGIN SELECT RAISE(ABORT,'unchanged declaration rewritten'); END; CREATE TRIGGER forbid_delete BEFORE DELETE ON dep_declaration_v1 BEGIN SELECT RAISE(ABORT,'unchanged declaration deleted'); END;").unwrap();
    assert_eq!(publish(&mut s,1,&cfg,&m,&BTreeSet::new()).unwrap().rewritten,0);
    // Fact changes make old manifests unusable even when the function keys match.
    apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2.jsonl","pay_v2.atto")],&[],Some("config")).unwrap();
    assert!(current(&s).is_err());
    let mut next=manifest(&s);
    for (id,e) in &mut next{if let Some(old)=m.get(id){*e=old.clone();}}
    // The pay_v2 fixture may change inventory; preserve only valid edges.
    let keys:BTreeSet<_>=next.keys().cloned().collect();
    for e in next.values_mut(){e.dependencies.retain(|d|keys.contains(&d.target));}
    add_known_calls(&s,&mut next);
    assert!(publish(&mut s,1,&cfg,&next,&keys).is_err());
    assert!(publish(&mut s,2,&cfg,&next,&BTreeSet::new()).is_err());
    s.conn.execute_batch("DROP TRIGGER forbid_update; DROP TRIGGER forbid_delete;").unwrap();
    publish(&mut s,2,&cfg,&next,&keys).unwrap();
    assert_eq!(current(&s).unwrap().unwrap().manifest,next);
}
#[test]
fn rejects_missing_and_stale_dependency_and_wrong_configuration(){
    let mut s=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    let mut m=manifest(&s);let all=m.keys().cloned().collect();let cfg=hex_sha256(b"config");
    let id=m.keys().next().unwrap().clone();
    assert!(publish(&mut s,1,&hex_sha256(b"other"),&m,&all).is_err());
    m.get_mut(&id).unwrap().dependencies.insert(Dependency{target:"src/missing.atto::fn/0".into(),dimension:Dimension::Interface,consumed:"0".repeat(64)});
    assert!(publish(&mut s,1,&cfg,&m,&all).is_err());
    assert!(current(&s).unwrap().is_none());
}

#[test]
fn exact_direct_call_cannot_be_omitted_from_manifest(){
    let mut s=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    let m=manifest(&s);
    let cfg=hex_sha256(b"config");
    let all=m.keys().cloned().collect();
    let (owner,dep)=m.iter().find_map(|(owner,e)|e.dependencies.iter().next().map(|d|(owner.clone(),d.clone()))).expect("fixture has exact direct call");
    let mut missing=m.clone();
    missing.get_mut(&owner).unwrap().dependencies.remove(&dep);
    assert!(publish(&mut s,1,&cfg,&missing,&all).is_err());
    assert!(current(&s).unwrap().is_none());
    publish(&mut s,1,&cfg,&m,&all).unwrap();
    assert_eq!(current(&s).unwrap().unwrap().manifest,m);
    // Simulate a malformed previously persisted manifest. Readers must
    // detect the omitted edge too, not just trust the generation number.
    s.conn.execute("DELETE FROM dep_consumed_v1 WHERE owner=?1 AND target=?2 AND dimension='interface'",
        rusqlite::params![owner,dep.target]).unwrap();
    assert!(current(&s).is_err());
}

#[test]
fn escape_scope_binding_fails_closed_across_fact_refresh() {
    use atto_index::{
        escape_manifest::current_scope_identity,
        escape_reference::{AllocationKind, Boundary, Coverage, escape_graph_digest,
            generate_exposure_certificate, verify_bound_exposure_certificate},
    };
    let mut s=Store::open_memory().unwrap();
    let owner="src/pay.atto::process/1";
    let cfg=hex_sha256(b"config");
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    assert!(current_scope_identity(&s,owner).is_err());
    let m=manifest(&s);
    let keys=m.keys().cloned().collect();
    publish(&mut s,1,&cfg,&m,&keys).unwrap();
    let old=current_scope_identity(&s,owner).unwrap();
    assert!(current_scope_identity(&s,"src/pay.atto::missing/0").is_err());
    let nodes=[AllocationKind::Closure,AllocationKind::Struct,AllocationKind::Class];
    let ids=[[1;32],[2;32],[3;32]];
    let edges=[(0,1),(1,2)];
    let roots=[(0,Boundary::Return)];
    let coverage=Coverage::CompleteGraph;
    let ranks=generate_exposure_certificate(&nodes,&edges,&roots,coverage).unwrap();
    let digest=escape_graph_digest(old,&ids,&nodes,&edges,&roots,coverage).unwrap();
    assert!(verify_bound_exposure_certificate(old,&ids,&nodes,&edges,&roots,
        coverage,digest,&ranks).is_ok());
    apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2.jsonl","pay_v2.atto")],&[],Some("config")).unwrap();
    assert!(current_scope_identity(&s,owner).is_err());
    let next=manifest(&s);
    let keys=next.keys().cloned().collect();
    publish(&mut s,2,&cfg,&next,&keys).unwrap();
    let fresh=current_scope_identity(&s,owner).unwrap();
    assert_ne!(fresh,old);
    assert!(verify_bound_exposure_certificate(fresh,&ids,&nodes,&edges,&roots,
        coverage,digest,&ranks).is_err());
}

#[test]
fn escape_sidecar_publication_and_query_are_generation_bound() {
    use atto_index::{
        escape_manifest::current_scope_identity, escape_store::{self,StableExplanation},
        escape_reference::{AllocationKind, Boundary, Coverage, escape_graph_digest,
            generate_exposure_certificate},
    };
    use serde_json::json;
    fn hex(bytes:[u8;32])->String {bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().concat()}
    let mut s=Store::open_memory().unwrap();
    let owner="src/pay.atto::process/1";
    let cfg=hex_sha256(b"config");
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    let m=manifest(&s);
    let keys=m.keys().cloned().collect();
    publish(&mut s,1,&cfg,&m,&keys).unwrap();
    let identity=current_scope_identity(&s,owner).unwrap();
    let nodes=[AllocationKind::Closure,AllocationKind::Struct,AllocationKind::Class];
    let ids=[[1;32],[2;32],[3;32]];
    let edges=[(0,1),(1,2)];
    let coverage=Coverage::CompleteGraph;
    let make=|roots:&[(usize,Boundary)]| {
        let ranks=generate_exposure_certificate(&nodes,&edges,roots,coverage).unwrap();
        let digest=escape_graph_digest(identity,&ids,&nodes,&edges,roots,coverage).unwrap();
        json!(["atto-escape-sidecar-v1-proposed",owner,
            [hex(identity.source_manifest),hex(identity.producer_identity),hex(identity.analysis_scope)],
            "complete",[[hex(ids[0]),"CLOSURE"],[hex(ids[1]),"STRUCT"],[hex(ids[2]),"CLASS"]],
            edges,roots.iter().map(|(i,b)|(*i,*b as u8)).collect::<Vec<_>>(),ranks,hex(digest)])
    };
    let good=make(&[(0,Boundary::Return)]);
    assert!(escape_store::explain(&s,owner,ids[2],Boundary::Return).is_err());
    escape_store::publish(&s,&good.to_string()).unwrap();
    escape_store::publish(&s,&good.to_string()).unwrap();
    assert_eq!(escape_store::explain(&s,owner,ids[2],Boundary::Return).unwrap(),
        StableExplanation::RetentionPath(ids.to_vec()));
    let hex_id=hex(ids[2]);
    let response=atto_index::mcp::call_tool(&s,None,"atto_index_escape_explain",
        &json!({"owner":owner,"allocation_id":hex_id,"boundary":"return"})).unwrap();
    assert_eq!(response["status"],"MAY_ESCAPE");
    assert_eq!(response["placement_authorized"],false);
    assert_eq!(response["path"].as_array().unwrap().len(),3);
    let query=format!("call atto_index_escape_explain\nowner = \"{owner}\"\nallocation_id = \"{hex_id}\"\nboundary = \"return\"");
    let via_aql=atto_index::mcp::call_tool(&s,None,"execute_aql",&json!({"query":query})).unwrap();
    assert_eq!(via_aql["status"],"MAY_ESCAPE");
    assert!(atto_index::mcp::call_tool(&s,None,"atto_index_escape_explain",
        &json!({"owner":owner,"allocation_id":hex_id,"boundary":"return","extra":1})).is_err());
    assert_eq!(escape_store::explain(&s,owner,ids[2],Boundary::Deferred).unwrap(),
        StableExplanation::NoKnownPath{partial:false});
    assert!(escape_store::explain(&s,owner,[9;32],Boundary::Return).is_err());
    let conflicting=make(&[(0,Boundary::Deferred)]);
    assert!(escape_store::publish(&s,&conflicting.to_string()).is_err());
    for (field,value) in [(0,json!("future-schema")),(3,json!("unknown")),(5,json!([[0,3]])),
        (6,json!([[0,3]])),(7,json!([])),(8,json!("00".repeat(32)))] {
        let mut bad=good.clone();
        bad[field]=value;
        assert!(escape_store::publish(&s,&bad.to_string()).is_err());
    }
    assert_eq!(escape_store::explain(&s,owner,ids[2],Boundary::Return).unwrap(),
        StableExplanation::RetentionPath(ids.to_vec()));
    // Receipt-only source-free mutations must reclaim the sidecar even if the
    // global generation row is accidentally unchanged.
    let remaining:i64=s.conn.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    assert_eq!(remaining,1);
    s.conn.execute("UPDATE unit_fact_receipts SET fact_sha256=?1 WHERE unit_id=(SELECT id FROM units WHERE path='pay.atto')",
        [hex_sha256(b"tampered-receipt")]).unwrap();
    let remaining:i64=s.conn.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    assert_eq!(remaining,0,"fact receipt mutation must reclaim escape payload");

    apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2.jsonl","pay_v2.atto")],&[],Some("config")).unwrap();
    assert!(escape_store::explain(&s,owner,ids[2],Boundary::Return).is_err());
    let remaining:i64=s.conn.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    assert_eq!(remaining,0,"fact refresh must reclaim stale escape payloads transactionally");
    let next=manifest(&s);
    let keys=next.keys().cloned().collect();
    publish(&mut s,2,&cfg,&next,&keys).unwrap();
    assert!(escape_store::publish(&s,&good.to_string()).is_err());
    assert!(escape_store::explain(&s,owner,ids[2],Boundary::Return).is_err());
}
