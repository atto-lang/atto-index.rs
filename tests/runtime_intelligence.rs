use atto_index::{coverage, store::Store};
use rusqlite::params;
use serde_json::json;

#[test]
fn diagnostic_cohort_and_site_receipts() {
    let root=std::env::temp_dir().join(format!("atto-fault-localization-{}",std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut store=Store::open(&root.join("static.sqlite")).unwrap();
    let facts=atto_index::facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
    atto_index::ingest::replace_unit(&mut store,&facts,None,0,0).unwrap();
    let digest=coverage::manifest_report(&store).unwrap()["static_manifest_sha256"].clone();
    let runtime=rusqlite::Connection::open(root.join("runtime.sqlite")).unwrap();
    runtime.execute_batch(include_str!("fixtures/coverage_v1.sql")).unwrap();
    let map="a".repeat(64);
    runtime.execute("INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux',?3,3)",
        params![map,json!({"build":{"static_manifest_sha256":digest,"artifact_sha256":"b".repeat(64)}}).to_string(),"d".repeat(40)]).unwrap();
    runtime.execute_batch("CREATE TABLE cov_run_bindings_v1(run_id TEXT PRIMARY KEY,map_id TEXT NOT NULL,test_sha256 TEXT NOT NULL,inventory_sha256 TEXT NOT NULL,artifact_sha256 TEXT NOT NULL);").unwrap();
    for i in 0..3 {
        runtime.execute("INSERT INTO cov_sites VALUES (?1,?2,?3,'region','f','src/pay.atto',2,3)",
            params![map,i,format!("site-{i}")]).unwrap();
    }
    for (run,test,complete,passed,lost) in [
        ("f1","fail1",1,0,"0"),("f2","fail2",1,0,"0"),("p1","pass1",1,1,"0"),
        ("p2","pass2",1,1,"0"),("d1","duplicate",1,0,"0"),("d2","duplicate",1,1,"0"),
        ("lost","lost",1,0,"1"),("partial","partial",0,0,"0"),("sat","sat",1,0,"0")
    ] {
        runtime.execute("INSERT INTO cov_runs VALUES (?1,?2,?3,?4,?5,?6,'fp')",
            params![run,map,test,complete,passed,lost]).unwrap();
    }
    for (run,ordinal,count) in [
        ("f1",0,10_i64),("f2",0,1),("f1",1,1),("p1",1,1),("p2",2,1),
        ("d1",2,1),("lost",2,1),("partial",2,1),("sat",0,4294967295),("sat",2,1)
    ] {
        runtime.execute("INSERT INTO cov_hits VALUES (?1,?2,?3,?4)",params![run,map,ordinal,count]).unwrap();
    }
    runtime.execute("INSERT INTO cov_assertions VALUES ('p1',?1,1,'asserted',1)",[&map]).unwrap();
    runtime.execute("INSERT INTO cov_run_bindings_v1 VALUES ('p1',?1,?2,?3,?4)",
        params![map,"e".repeat(64),"f".repeat(64),"b".repeat(64)]).unwrap();
    drop(runtime);
    store.attach_readonly("runtime",&root.join("runtime.sqlite")).unwrap();
    let v=coverage::fault_localization(&store,&map,100).unwrap();
    assert_eq!(v["passing_tests"],2);
    assert_eq!(v["failing_tests"],2);
    assert_eq!(v["excluded_receipts"],5);
    assert_eq!(v["candidate_count"],2);
    assert_eq!(v["sites"][0]["ordinal"],0);
    assert_eq!(v["sites"][0]["ochiai"],1.0);
    assert_eq!(v["sites"][1]["ochiai"],0.5);
    assert_eq!(v["sites"][0]["mapping"],"unmapped");
    assert_eq!(v["can_skip_tests"],false);
    let args=json!({"map_id":map,"limit":100});
    assert_eq!(atto_index::mcp::call_tool(&store,None,"atto_index_fault_localization",&args).unwrap(),v);
    let aql=format!("call atto_index_fault_localization\nmap_id = \"{map}\"\nlimit = 100");
    assert_eq!(atto_index::mcp::call_tool(&store,None,"execute_aql",&json!({"query":aql})).unwrap(),v);
    for (site,test,contract,expected) in [
        ("site-1","pass1","asserted","declared_assertion_match"),
        ("site-1","pass1","wrong","observed_without_named_assertion"),
        ("site-1","pass2","asserted","not_observed"),
        ("site-1","fail1","asserted","invalid_execution"),
        ("site-1","duplicate","asserted","duplicate_test_receipts"),
        ("site-1","absent","asserted","missing_test_receipt"),
        ("unknown","pass1","asserted","unknown_site"),
        ("site-2","sat","asserted","invalid_execution"),
    ] {
        let args=json!({"map_id":map,"semantic_id":site,"test_id":test,"contract_id":contract});
        let result=coverage::contract_evidence(&store,&map,site,test,contract).unwrap();
        assert_eq!(result["status"],expected);
        assert_eq!(result["merge_eligible"],false);
        assert_eq!(atto_index::mcp::call_tool(&store,None,"atto_index_contract_evidence",&args).unwrap(),result);
        let aql=format!("call atto_index_contract_evidence\nmap_id = \"{map}\"\nsemantic_id = \"{site}\"\ntest_id = \"{test}\"\ncontract_id = \"{contract}\"");
        assert_eq!(atto_index::mcp::call_tool(&store,None,"execute_aql",&json!({"query":aql})).unwrap(),result);
    }
    let snapshot=coverage::pr_snapshot(&store).unwrap();
    let mut inventory=json!({"map_id":map,"snapshot_id":snapshot["snapshot_id"],
        "static_manifest_sha256":digest,"obligations":[
        {"semantic_id":"site-1","test_id":"pass1","contract_id":"asserted"},
        {"semantic_id":"site-1","test_id":"pass1","contract_id":"wrong"},
        {"semantic_id":"unknown","test_id":"pass1","contract_id":"asserted"},
        {"semantic_id":"site-1","test_id":"absent","contract_id":"asserted"}]});
    let report=coverage::contract_inventory(&store,&inventory).unwrap();
    assert_eq!(report["matched_count"],1);
    assert_eq!(report["unmatched_count"],3);
    assert_eq!(report["obligations"].as_array().unwrap().len(),4);
    assert_eq!(report["all_declared_obligations_match"],false);
    assert_eq!(report["merge_eligible"],false);
    assert_eq!(atto_index::mcp::call_tool(&store,None,"atto_index_contract_inventory",&inventory).unwrap(),report);
    inventory["obligations"].as_array_mut().unwrap().reverse();
    assert_eq!(coverage::contract_inventory(&store,&inventory).unwrap(),report);
    let duplicate=inventory["obligations"][0].clone();
    inventory["obligations"].as_array_mut().unwrap().push(duplicate);
    assert!(coverage::contract_inventory(&store,&inventory).is_err());
    inventory["obligations"].as_array_mut().unwrap().pop();
    let mut bound=json!({"map_id":map,"snapshot_id":snapshot["snapshot_id"],
        "static_manifest_sha256":digest,"obligations":[
        {"semantic_id":"site-1","test_id":"pass1","contract_id":"asserted"}],
        "content_binding":{"source_tree":"d".repeat(40),"artifact_sha256":"b".repeat(64),
        "inventory_sha256":"f".repeat(64),"tests":[{"test_id":"pass1","test_sha256":"e".repeat(64)}]}});
    let matched=coverage::contract_inventory(&store,&bound).unwrap();
    assert_eq!(matched["all_declared_obligations_match"],true);
    assert_eq!(matched["obligations"][0]["content_binding_status"],"declared_match");
    bound["content_binding"]["tests"][0]["test_sha256"]=json!("0".repeat(64));
    let stale=coverage::contract_inventory(&store,&bound).unwrap();
    assert_eq!(stale["all_declared_obligations_match"],false);
    assert_eq!(stale["obligations"][0]["status"],"content_binding_mismatch");
    bound["content_binding"]["tests"][0]["test_id"]=json!("pass2");
    assert!(coverage::contract_inventory(&store,&bound).is_err());
    bound["content_binding"]["tests"][0]["test_id"]=json!("pass1");
    bound["content_binding"]["source_tree"]=json!("0".repeat(40));
    assert!(coverage::contract_inventory(&store,&bound).is_err());
    inventory["snapshot_id"]=json!("0".repeat(64));
    assert!(coverage::contract_inventory(&store,&inventory).is_err());
    assert!(store.conn.is_autocommit());
    let page=coverage::site_test_evidence(&store,&map,"site-1","",100).unwrap();
    let receipts=page["receipts"].as_array().unwrap();
    assert_eq!(receipts.len(),9);
    assert!(receipts.iter().any(|r|r["run_id"]=="f1" && r["passed"]==false && r["hit_count"]==1));
    assert!(receipts.iter().any(|r|r["run_id"]=="p1" && r["has_eligible_assertion"]==true));
    assert!(receipts.iter().any(|r|r["run_id"]=="f2" && r["hit_count"].is_null()));
    assert_eq!(page["mapping"],"unmapped");
    let lookup=|id:&str|receipts.iter().find(|r|r["run_id"]==id).unwrap();
    assert_eq!(lookup("f1")["diagnostic_cohort_eligible"],true);
    assert_eq!(lookup("sat")["diagnostic_exclusions"],json!(["saturated_counter"]));
    assert_eq!(lookup("d1")["diagnostic_exclusions"],json!(["duplicate_test_id"]));
    assert_eq!(lookup("d2")["diagnostic_exclusions"],json!(["duplicate_test_id"]));
    assert_eq!(lookup("lost")["diagnostic_exclusions"],json!(["lost_events"]));
    assert_eq!(lookup("partial")["diagnostic_exclusions"],json!(["incomplete"]));
    assert_eq!(lookup("p1")["assertion_contracts"],json!([{"contract_id":"asserted","passed":true,"eligible_assertion_receipt":true}]));
    assert_eq!(lookup("f1")["assertion_contracts"],json!([]));
    assert_eq!(lookup("p1")["assertion_contracts_truncated"],false);
    let diff=coverage::compare_runs(&store,&map,"f1","p2",-1,2).unwrap();
    assert_eq!(diff["changes"][0]["change"],"left_only_hit");
    assert_eq!(diff["changes"][1]["change"],"left_only_hit");
    assert_eq!(diff["truncated"],true);
    assert_eq!(diff["next_after"],1);
    let next=coverage::compare_runs(&store,&map,"f1","p2",1,2).unwrap();
    assert_eq!(next["changes"][0]["change"],"right_only_hit");
    assert_eq!(next["truncated"],false);
    assert!(coverage::compare_runs(&store,&map,"f1","sat",-1,30).is_err());
    assert!(coverage::compare_runs(&store,&map,"f1","partial",-1,30).is_err());
    assert!(coverage::compare_runs(&store,&map,"f1","lost",-1,30).is_err());
    assert!(coverage::compare_runs(&store,&map,"f1","f1",-1,30).is_err());
    assert_eq!(atto_index::mcp::call_tool(&store,None,"atto_index_compare_runs",
        &json!({"map_id":map,"left_run":"f1","right_run":"p2","limit":2})).unwrap(),diff);
    assert!(coverage::fault_localization(&store,&"b".repeat(64),30).is_err());
    assert!(coverage::site_test_evidence(&store,&map,"unknown","",30).is_err());
    assert!(store.conn.is_autocommit());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
