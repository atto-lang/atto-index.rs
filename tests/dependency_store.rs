
use atto_index::{dependency_store::{current,publish,capture_fact_digest},dependencies::{Manifest,Entry,Fingerprints,Dependency,Dimension},facts,ingest::{PreparedUnit,apply_refresh_with_identity},store::Store,update::hex_sha256};

use std::collections::BTreeSet;
fn fixture(name: &str, source: &str) -> PreparedUnit {
    let unit =
        facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()).unwrap();
    let source = std::fs::read_to_string(format!("tests/fixtures/src/{source}")).unwrap();
    PreparedUnit {
        unit,
        size: source.len() as i64,
        source,
        mtime_ns: 1,
    }
}
fn manifest(s: &Store) -> Manifest {
    let mut st = s.conn.prepare("SELECT key FROM functions").unwrap();
    let mut result = st
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| {
            let id = r.unwrap();
            let f = Fingerprints::new(id.as_bytes(), b"body", b"analysis");
            (
                id,
                Entry {
                    fingerprints: f,
                    dependencies: BTreeSet::new(),
                },
            )
        })
        .collect::<Manifest>();
    add_known_calls(s, &mut result);
    result
}
fn add_known_calls(s: &Store, m: &mut Manifest) {
    let mut st=s.conn.prepare("SELECT DISTINCT c.fn,c.callee FROM calls c JOIN functions f ON f.key=c.callee WHERE c.call_kind='call' AND c.certainty='EXACT'").unwrap();
    let rows = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap();
    for row in rows {
        let (owner, target) = row.unwrap();
        let consumed = m[&target].fingerprints.interface.clone();
        m.get_mut(&owner).unwrap().dependencies.insert(Dependency {
            target,
            dimension: Dimension::Interface,
            consumed,
        });
    }
}
#[test]

fn persistent_manifest_freshness_and_no_rewrites(){
    let mut s=Store::open_memory().unwrap();
    let cfg=hex_sha256(b"config");
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto"),fixture("actors.jsonl","actors.atto")],&[],Some("config")).unwrap();
    let facts=capture_fact_digest(&s).unwrap();
    let mut m=manifest(&s);
    let target="src/pay.atto::calculate_tax/1";let owner="src/pay.atto::process/1";
    let consumed=m[target].fingerprints.interface.clone();
    m.get_mut(owner).unwrap().dependencies.insert(Dependency{target:target.into(),dimension:Dimension::Interface,consumed});
    let all=m.keys().cloned().collect();
    assert!(publish(&mut s,1,&cfg,&facts,&m,&BTreeSet::new()).is_err());
    assert_eq!(publish(&mut s,1,&cfg,&facts,&m,&all).unwrap().rewritten,m.len());
    assert_eq!(current(&s).unwrap().unwrap().manifest,m);
    s.conn.execute_batch("CREATE TRIGGER forbid_update BEFORE UPDATE ON dep_declaration_v1 BEGIN SELECT RAISE(ABORT,'unchanged declaration rewritten'); END; CREATE TRIGGER forbid_delete BEFORE DELETE ON dep_declaration_v1 BEGIN SELECT RAISE(ABORT,'unchanged declaration deleted'); END;").unwrap();
    assert_eq!(publish(&mut s,1,&cfg,&facts,&m,&BTreeSet::new()).unwrap().rewritten,0);

    // Fact changes make old manifests unusable even when the function keys match.
    apply_refresh_with_identity(
        &mut s,
        1,
        &[fixture("pay_v2.jsonl", "pay_v2.atto")],
        &[],
        Some("config"),
    )
    .unwrap();
    assert!(current(&s).is_err());

    let next_facts=capture_fact_digest(&s).unwrap();
    let mut next=manifest(&s);
    for (id,e) in &mut next{if let Some(old)=m.get(id){*e=old.clone();}}
    // The pay_v2 fixture may change inventory; preserve only valid edges.
    let keys:BTreeSet<_>=next.keys().cloned().collect();
    for e in next.values_mut(){e.dependencies.retain(|d|keys.contains(&d.target));}
    add_known_calls(&s,&mut next);
    assert!(publish(&mut s,1,&cfg,&facts,&next,&keys).is_err());
    assert!(publish(&mut s,2,&cfg,&next_facts,&next,&BTreeSet::new()).is_err());
    s.conn.execute_batch("DROP TRIGGER forbid_update; DROP TRIGGER forbid_delete;").unwrap();
    publish(&mut s,2,&cfg,&next_facts,&next,&keys).unwrap();
    assert_eq!(current(&s).unwrap().unwrap().manifest,next);
}
#[test]
fn rejects_missing_and_stale_dependency_and_wrong_configuration(){
    let mut s=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    let facts=capture_fact_digest(&s).unwrap();
    let mut m=manifest(&s);let all=m.keys().cloned().collect();let cfg=hex_sha256(b"config");
    let id=m.keys().next().unwrap().clone();
    assert!(publish(&mut s,1,&hex_sha256(b"other"),&facts,&m,&all).is_err());
    m.get_mut(&id).unwrap().dependencies.insert(Dependency{target:"src/missing.atto::fn/0".into(),dimension:Dimension::Interface,consumed:"0".repeat(64)});
    assert!(publish(&mut s,1,&cfg,&facts,&m,&all).is_err());

    assert!(current(&s).unwrap().is_none());
}

#[test]

fn exact_direct_call_cannot_be_omitted_from_manifest(){
    let mut s=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    let facts=capture_fact_digest(&s).unwrap();
    let m=manifest(&s);
    let cfg=hex_sha256(b"config");
    let all=m.keys().cloned().collect();
    let (owner,dep)=m.iter().find_map(|(owner,e)|e.dependencies.iter().next().map(|d|(owner.clone(),d.clone()))).expect("fixture has exact direct call");
    let mut missing=m.clone();
    missing.get_mut(&owner).unwrap().dependencies.remove(&dep);
    assert!(publish(&mut s,1,&cfg,&facts,&missing,&all).is_err());
    assert!(current(&s).unwrap().is_none());
    publish(&mut s,1,&cfg,&facts,&m,&all).unwrap();
    assert_eq!(current(&s).unwrap().unwrap().manifest,m);

    // Simulate a malformed previously persisted manifest. Readers must
    // detect the omitted edge too, not just trust the generation number.
    s.conn
        .execute(
            "DELETE FROM dep_consumed_v1 WHERE owner=?1 AND target=?2 AND dimension='interface'",
            rusqlite::params![owner, dep.target],
        )
        .unwrap();
    assert!(current(&s).is_err());
}

#[test]

fn same_generation_and_configuration_do_not_identify_different_facts(){
    let mut a=Store::open_memory().unwrap();let mut b=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut a,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    apply_refresh_with_identity(&mut b,0,&[fixture("pay_v2.jsonl","pay_v2.atto")],&[],Some("config")).unwrap();
    let fa=capture_fact_digest(&a).unwrap();let fb=capture_fact_digest(&b).unwrap();
    assert_ne!(fa,fb);
    let m=manifest(&b);let all=m.keys().cloned().collect();
    assert!(publish(&mut b,1,&hex_sha256(b"config"),&fa,&m,&all).is_err());
    assert!(current(&b).unwrap().is_none());
    publish(&mut b,1,&hex_sha256(b"config"),&fb,&m,&all).unwrap();
    assert_eq!(current(&b).unwrap().unwrap().facts_sha256,fb);
}

#[test]
fn combined_publication_rolls_back_facts_on_manifest_failure(){
    use atto_index::dependency_store::{apply_combined,CombinedRefresh};
    let mut s=Store::open_memory().unwrap();let mut staged=Store::open_memory().unwrap();
    for db in [&mut s,&mut staged] {
        apply_refresh_with_identity(db,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    }
    let before=capture_fact_digest(&s).unwrap();
    let old=manifest(&s);let receipts=old.keys().cloned().collect();
    publish(&mut s,1,&hex_sha256(b"config"),&before,&old,&receipts).unwrap();
    let old_snapshot=current(&s).unwrap().unwrap();
    fn bundles(s:&Store)->Vec<(String,String,Vec<u8>)>{
        let mut stmt=s.conn.prepare("SELECT u.path,b.payload_sha256,b.payload FROM unit_local_fact_bundles b JOIN units u ON u.id=b.unit_id ORDER BY u.path").unwrap();
        stmt.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
    }
    let prior_bundles=bundles(&s);
    assert!(!prior_bundles.is_empty());
    apply_refresh_with_identity(&mut staged,1,&[fixture("pay_v2.jsonl","pay_v2.atto")],&[],Some("config")).unwrap();
    let after=capture_fact_digest(&staged).unwrap();
    let next=manifest(&staged);let all=next.keys().cloned().collect();
    let units=[fixture("pay_v2.jsonl","pay_v2.atto")];
    let empty=BTreeSet::new();
    let cfg=hex_sha256(b"config");
    let mut change=CombinedRefresh{base_generation:1,base_facts_sha256:&before,base_config_sha256:Some(&cfg),units:&units,removed:&[],identity:"config",
        final_facts_sha256:&after,manifest:&next,reanalyzed:&empty};
    change.base_config_sha256=None;
    assert!(apply_combined(&mut s,&change).is_err());
    change.base_config_sha256=Some(&cfg);
    assert!(apply_combined(&mut s,&change).is_err());
    assert_eq!(s.generation().unwrap(),1);
    assert_eq!(capture_fact_digest(&s).unwrap(),before);
    assert_eq!(current(&s).unwrap().unwrap(),old_snapshot);
    change.reanalyzed=&all;change.final_facts_sha256=&before;
    assert!(apply_combined(&mut s,&change).is_err());
    assert_eq!(current(&s).unwrap().unwrap(),old_snapshot);
    change.final_facts_sha256=&after;
    s.conn.execute_batch("CREATE TRIGGER fail_publish BEFORE UPDATE ON dep_snapshot_v1 BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    assert!(apply_combined(&mut s,&change).is_err());
    assert_eq!(s.generation().unwrap(),1);
    assert_eq!(capture_fact_digest(&s).unwrap(),before);
    assert_eq!(current(&s).unwrap().unwrap(),old_snapshot);
    assert_eq!(bundles(&s),prior_bundles);
    s.conn.execute_batch("DROP TRIGGER fail_publish").unwrap();
    let p=apply_combined(&mut s,&change).unwrap();
    assert_eq!(bundles(&s),bundles(&staged));
    assert_eq!(p.manifest.generation,2);
    assert_eq!(current(&s).unwrap().unwrap().manifest,next);
    assert_eq!(capture_fact_digest(&s).unwrap(),after);
    assert!(apply_combined(&mut s,&change).is_err());
    let noop=CombinedRefresh{base_generation:2,base_facts_sha256:&after,base_config_sha256:Some(&cfg),units:&[],removed:&[],identity:"config",
        final_facts_sha256:&after,manifest:&next,reanalyzed:&empty};
    let p=apply_combined(&mut s,&noop).unwrap();
    assert_eq!((p.fact_rows,p.removed_units,p.manifest.rewritten,p.manifest.removed,p.manifest.generation),(0,0,0,0,2));
}

#[test]
fn combined_publication_pins_reader_and_rejects_stale_writer() {
    use atto_index::dependency_store::{apply_combined, CombinedRefresh};
    // Separate SQLite connections, not independent in-memory databases.
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }
    let root = std::env::temp_dir().join(format!(
        "atto-index-combined-wal-{}-{:?}", std::process::id(), std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let temp = Temp(root);
    let path = temp.0.join("index.db");
    let mut writer = Store::open(&path).unwrap();
    let mut staged = Store::open_memory().unwrap();
    for db in [&mut writer, &mut staged] {
        apply_refresh_with_identity(db, 0, &[fixture("pay.jsonl", "pay.atto")], &[], Some("config")).unwrap();
    }
    let before = capture_fact_digest(&writer).unwrap();
    let old = manifest(&writer);
    let all = old.keys().cloned().collect();
    let cfg = hex_sha256(b"config");
    publish(&mut writer, 1, &cfg, &before, &old, &all).unwrap();
    let reader = Store::open_readonly(&path).unwrap();
    let mut stale_writer = Store::open(&path).unwrap();
    let old_snapshot = current(&reader).unwrap().unwrap();
    assert_eq!(old_snapshot.generation, 1);
    apply_refresh_with_identity(&mut staged, 1, &[fixture("pay_v2.jsonl", "pay_v2.atto")], &[], Some("config")).unwrap();
    let after = capture_fact_digest(&staged).unwrap();
    let next = manifest(&staged);
    let receipts = next.keys().cloned().collect();
    let units = [fixture("pay_v2.jsonl", "pay_v2.atto")];
    let change = CombinedRefresh {
        base_generation: 1, base_facts_sha256: &before, base_config_sha256: Some(&cfg),
        units: &units, removed: &[], identity: "config",
        final_facts_sha256: &after, manifest: &next, reanalyzed: &receipts,
    };
    // Independently vary the three base pins and the final fact digest.
    // Every nonempty mismatch combination must preserve the old publication.
    let wrong_config = hex_sha256(b"wrong-config");
    let wrong_base_facts = hex_sha256(b"wrong-base-facts");
    let wrong_final_facts = hex_sha256(b"wrong-final-facts");
    for mask in 1u8..16 {
        let bad = CombinedRefresh {
            base_generation: if mask & 1 != 0 { 2 } else { 1 },
            base_facts_sha256: if mask & 2 != 0 { &wrong_base_facts } else { &before },
            base_config_sha256: Some(if mask & 4 != 0 { &wrong_config } else { &cfg }),
            units: &units,
            removed: &[],
            identity: "config",
            final_facts_sha256: if mask & 8 != 0 { &wrong_final_facts } else { &after },
            manifest: &next,
            reanalyzed: &receipts,
        };
        assert!(apply_combined(&mut writer, &bad).is_err(), "accepted mismatched pins {mask:04b}");
        assert!(writer.conn.is_autocommit(), "leaked transaction {mask:04b}");
        assert_eq!(writer.generation().unwrap(), 1);
        assert_eq!(capture_fact_digest(&writer).unwrap(), before);
        assert_eq!(current(&writer).unwrap().unwrap(), old_snapshot);
        assert_eq!(current(&reader).unwrap().unwrap(), old_snapshot);
        assert_eq!(current(&stale_writer).unwrap().unwrap(), old_snapshot);
    }
    // A separate connection already owns the write lock. Admission must
    // fail without publishing facts, leaking a transaction, or changing
    // the reader's committed state. Retry after the lock is released.
    writer.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    stale_writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let failure = apply_combined(&mut writer, &change).expect_err("writer admission must fail");
    assert!(failure.to_string().contains("database is locked"), "unexpected failure: {failure}");
    assert!(writer.conn.is_autocommit());
    assert_eq!(writer.generation().unwrap(), 1);
    assert_eq!(capture_fact_digest(&writer).unwrap(), before);
    assert_eq!(current(&writer).unwrap().unwrap(), old_snapshot);
    stale_writer.conn.execute_batch("ROLLBACK").unwrap();
    assert!(stale_writer.conn.is_autocommit());
    // Force a real SQLITE_FULL after facts have been updated, rather than
    // merely raising an application-level error. The small fixture has far
    // less than 16 MiB of free pages. Limit the writer's database page count,
    // then grow a side table inside a late manifest trigger. This is SQLite
    // capacity exhaustion, not an OS filesystem-full simulation.
    writer.conn.execute_batch(
        "CREATE TABLE capacity_probe(payload BLOB);
         CREATE TRIGGER fail_capacity BEFORE UPDATE ON dep_snapshot_v1
         BEGIN INSERT INTO capacity_probe VALUES(zeroblob(16777216)); END;"
    ).unwrap();
    let pages: i64 = writer.conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
    let original_max: i64 = writer.conn.query_row("PRAGMA max_page_count", [], |r| r.get(0)).unwrap();
    let limit: i64 = writer.conn.query_row(&format!("PRAGMA max_page_count={pages}"), [], |r| r.get(0)).unwrap();
    assert_eq!(limit, pages);
    // read_snapshot must pin both the facts generation and manifest generation.
    // Read SQL directly here: current() itself opens a read transaction.
    reader.read_snapshot(|s| {
        let pinned = |db: &Store| -> (i64, i64, String) {
            let (manifest_generation, digest) = db.conn.query_row(
                "SELECT fact_generation,facts_sha256 FROM dep_snapshot_v1 WHERE singleton=1",
                [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            ).unwrap();
            (db.generation().unwrap(), manifest_generation, digest)
        };
        assert_eq!(pinned(s), (1, 1, before.clone()));
        let failure = apply_combined(&mut writer, &change).expect_err("capacity-limited refresh must fail");
        assert!(failure.to_string().contains("database or disk is full"), "unexpected failure: {failure}");
        assert_eq!(writer.generation().unwrap(), 1);
        assert_eq!(capture_fact_digest(&writer).unwrap(), before);
        assert_eq!(current(&writer).unwrap().unwrap(), old_snapshot);
        let count: i64 = writer.conn.query_row("SELECT COUNT(*) FROM capacity_probe", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
        let integrity: String = writer.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(integrity, "ok");
        assert!(writer.conn.is_autocommit(), "failed refresh leaked writer transaction");
        assert_eq!(pinned(s), (1, 1, before.clone()));
        // A distinct connection can acquire the writer lock after rollback.
        stale_writer.conn.execute_batch("BEGIN IMMEDIATE; ROLLBACK;").unwrap();
        assert!(stale_writer.conn.is_autocommit());
        assert_eq!(current(&stale_writer).unwrap().unwrap(), old_snapshot);
        assert_eq!(capture_fact_digest(&stale_writer).unwrap(), before);
        let restored: i64 = writer.conn.query_row(&format!("PRAGMA max_page_count={original_max}"), [], |r| r.get(0)).unwrap();
        assert_eq!(restored, original_max);
        writer.conn.execute_batch("DROP TRIGGER fail_capacity; DROP TABLE capacity_probe;").unwrap();
        assert_eq!(apply_combined(&mut writer, &change).unwrap().manifest.generation, 2);
        assert!(writer.conn.is_autocommit());
        assert!(apply_combined(&mut stale_writer, &change).is_err());
        assert!(stale_writer.conn.is_autocommit());
        assert_eq!(pinned(s), (1, 1, before.clone()));
        Ok(())
    }).unwrap();
    let fresh = current(&reader).unwrap().unwrap();
    assert_eq!(fresh.generation, 2);
    assert_eq!(fresh.facts_sha256, after);
    assert_eq!(fresh.manifest, next);
    assert_eq!(capture_fact_digest(&stale_writer).unwrap(), after);
    assert_eq!(current(&stale_writer).unwrap().unwrap(), fresh);
    drop(reader);
    drop(stale_writer);
    drop(writer);
    let reopened = Store::open_readonly(&path).unwrap();
    assert_eq!(reopened.generation().unwrap(), 2);
    assert_eq!(capture_fact_digest(&reopened).unwrap(), after);
    assert_eq!(current(&reopened).unwrap().unwrap(), fresh);

}

#[test]
fn pinned_pr_receipt_requires_exact_static_and_dependency_inventory(){
    use atto_index::{coverage::pr_snapshot,dependency_store::pr_dependency_receipt};
    let mut s=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay.jsonl","pay.atto")],&[],Some("config")).unwrap();
    let m=manifest(&s);
    let all=m.keys().cloned().collect();
    let facts=capture_fact_digest(&s).unwrap();
    let cfg=hex_sha256(b"config");
    let static_report=pr_snapshot(&s).unwrap();
    let rows:Vec<_>=m.iter().map(|(id,e)|{
        let f=&e.fingerprints;
        let edges:Vec<_>=e.dependencies.iter().map(|d|{
            let label=match d.dimension{Dimension::Interface=>"interface",Dimension::Implementation=>"implementation",Dimension::Analysis=>"analysis"};
            serde_json::json!([d.target,label,d.consumed])
        }).collect();
        serde_json::json!([id,f.interface,f.implementation,f.analysis,edges])
    }).collect();
    let dep=hex_sha256(&serde_json::to_vec(&serde_json::json!(["atto-pr-dependency-manifest-v1",rows])).unwrap());
    let pins=[static_report["snapshot_id"].as_str().unwrap(),static_report["static_manifest_sha256"].as_str().unwrap(),cfg.as_str(),facts.as_str(),dep.as_str()];
    assert!(pr_dependency_receipt(&s,pins).is_err());
    publish(&mut s,1,&cfg,&facts,&m,&all).unwrap();
    let report=pr_dependency_receipt(&s,pins).unwrap();
    assert_eq!(report["status"],"DECLARED_IDENTITY_MATCH");
    assert_eq!(report["dependency_complete"],false);
    assert_eq!(report["can_skip_tests"],false);
    assert_eq!(report["merge_eligible"],false);
    let other="f".repeat(64);
    for i in 0..pins.len(){
        let mut wrong=pins;
        wrong[i]=&other;
        assert!(pr_dependency_receipt(&s,wrong).is_err());
    }
    apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2.jsonl","pay_v2.atto")],&[],Some("config")).unwrap();
    assert!(pr_dependency_receipt(&s,pins).is_err());
}
