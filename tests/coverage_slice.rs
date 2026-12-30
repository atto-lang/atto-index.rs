use atto_index::{coverage, ingest, mcp, store::Store};
use rusqlite::params;
use serde_json::{json, Value};

#[test]
fn seeded_failure_preserves_unknown_and_unobserved_static_dependencies() {
    let root=std::env::temp_dir().join(format!("atto-coverage-slice-{}",std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut store=Store::open(&root.join("static.sqlite")).unwrap();
    let mut text=String::new();
    for raw in include_str!("fixtures/pay.jsonl").lines() {
        let mut row:Value=serde_json::from_str(raw).unwrap();
        if row["kind"]=="site" && row["fn"]=="process/1" {
            if let Some(line)=row["line"].as_i64() {
                row["id"]=json!(format!("process/1/site/{line}"));
            }
        }
        text.push_str(&row.to_string());
        text.push('\n');
    }
    let facts=atto_index::facts::parse(&text).unwrap();
    ingest::replace_unit(&mut store,&facts,None,0,0).unwrap();
    let digest=coverage::manifest_report(&store).unwrap()["static_manifest_sha256"].clone();
    let runtime=rusqlite::Connection::open(root.join("runtime.sqlite")).unwrap();
    runtime.execute_batch(include_str!("fixtures/coverage_v1.sql")).unwrap();
    let map="a".repeat(64);
    runtime.execute("INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux','tree',5)",
        params![map,json!({"build":{"static_manifest_sha256":digest}}).to_string()]).unwrap();
    let key=|line:i64|format!("src/pay.atto::process/1/site/{line}");
    for (ordinal,id,line,column,kind) in [
        (0,key(18),18,3,"region"),(1,key(16),16,3,"region"),
        (2,key(17),17,99,"region"),(3,key(15),15,3,"branch"),
        (4,"unrelated".to_owned(),14,3,"region")
    ] {
        runtime.execute("INSERT INTO cov_sites VALUES (?1,?2,?3,?4,'process','src/pay.atto',?5,?6)",
            params![map,ordinal,id,kind,line,column]).unwrap();
    }
    for (run,passed,complete,lost) in [("failed",0,1,"0"),("pass",1,1,"0"),("partial",0,0,"0"),("lost",0,1,"1"),("sat",0,1,"0")] {
        runtime.execute("INSERT INTO cov_runs VALUES (?1,?2,?1,?3,?4,?5,'fp')",
            params![run,map,complete,passed,lost]).unwrap();
    }
    for (run,ordinal,count) in [("failed",0,3_i64),("failed",2,9),("failed",3,1),("failed",4,2),("pass",1,5),("sat",0,1),("sat",4,4294967295)] {
        runtime.execute("INSERT INTO cov_hits VALUES (?1,?2,?3,?4)",params![run,map,ordinal,count]).unwrap();
    }
    runtime.execute("INSERT INTO cov_assertions VALUES ('failed',?1,0,'cleanup-obligation',0)",[&map]).unwrap();
    drop(runtime);
    store.attach_readonly("runtime",&root.join("runtime.sqlite")).unwrap();
    let seed=key(18);
    let report=coverage::coverage_slice(&store,&map,"failed",&seed,8,50,true).unwrap();
    assert_eq!(report["schema"],"atto-failure-investigation-seed-v1");
    assert_eq!(report["seed"]["hit_count"],3);
    assert_eq!(report["seed_assertions"],json!([{"contract_id":"cleanup-obligation","passed":false}]));
    assert_eq!(report["static_slice"],atto_index::query::Index::new(&store.conn).slice("src/pay.atto:18",true,8,50).unwrap());
    let rows=report["runtime_annotations"].as_array().unwrap();
    let site=|line| rows.iter().flat_map(|r|r["sites"].as_array().unwrap()).find(|s|s["semantic_id"]==key(line)).unwrap();
    assert_eq!(site(18)["observation"],"observed_hit");
    assert_eq!(site(16)["observation"],"no_recorded_hit");
    assert_eq!(site(17)["observation"],"unknown_unmapped");
    assert_eq!(site(15)["observation"],"unknown_unmapped");
    assert_eq!(site(14)["observation"],"unknown_unmapped");
    assert_eq!(report["merge_eligible"],false);
    let args=json!({"map_id":map,"run_id":"failed","semantic_id":seed,"depth":8,"limit":50});
    assert_eq!(mcp::call_tool(&store,None,"atto_index_investigate_failure",&args).unwrap(),report);
    let aql=format!("call atto_index_investigate_failure\nmap_id = \"{map}\"\nrun_id = \"failed\"\nsemantic_id = \"{seed}\"\ndepth = 8\nlimit = 50");
    assert_eq!(mcp::call_tool(&store,None,"execute_aql",&json!({"query":aql})).unwrap(),report);
    for run in ["partial","lost","sat","pass"] {
        assert!(coverage::coverage_slice(&store,&map,run,&seed,8,50,true).is_err());
    }
    assert!(coverage::coverage_slice(&store,&map,"failed",&key(16),8,50,true).is_err());
    assert!(coverage::coverage_slice(&store,&map,"failed",&key(17),8,50,false).is_err());
    assert!(coverage::coverage_slice(&store,&map,"failed","unrelated",8,50,false).is_err());
    assert!(coverage::coverage_slice(&store,&"b".repeat(64),"failed",&seed,8,50,true).is_err());
    assert!(coverage::coverage_slice(&store,&map,"failed",&seed,9,50,true).is_err());
    assert!(coverage::coverage_slice(&store,&map,"failed",&seed,8,51,true).is_err());
    let unobserved=coverage::coverage_slice(&store,&map,"failed",&key(16),8,50,false).unwrap();
    assert!(unobserved["seed"]["hit_count"].is_null());
    let diff=coverage::differential_slice(&store,&map,"failed","pass",&seed,8,50).unwrap();
    assert_eq!(diff["static_slice"],report["static_slice"]);
    let differences=diff["runtime_annotations"].as_array().unwrap();
    let ds=|line|differences.iter().flat_map(|r|r["sites"].as_array().unwrap()).find(|s|s["semantic_id"]==key(line)).unwrap();
    assert_eq!(ds(18)["comparison"],"left_only_hit");
    assert_eq!(ds(16)["comparison"],"right_only_hit");
    assert_eq!(ds(17)["comparison"],"unknown_unmapped");
    assert_eq!(ds(18)["left_hit_count"],3);
    assert!(ds(18)["right_hit_count"].is_null());
    assert_eq!(diff["left"]["seed_assertions"],report["seed_assertions"]);
    assert_eq!(diff["assertion_comparison"]["rows"],json!([{"contract_id":"cleanup-obligation",
        "left":"failed","right":"not_recorded","comparison":"left_only_recorded"}]));
    assert_eq!(diff["assertion_comparison"]["complete_returned_inventory"],true);
    assert_eq!(mcp::call_tool(&store,None,"atto_index_differential_slice",&json!({"map_id":map,"left_run":"failed","right_run":"pass","semantic_id":seed,"depth":8,"limit":50})).unwrap(),diff);
    let aql=format!("call atto_index_differential_slice\nmap_id = \"{map}\"\nleft_run = \"failed\"\nright_run = \"pass\"\nsemantic_id = \"{seed}\"\ndepth = 8\nlimit = 50");
    assert_eq!(mcp::call_tool(&store,None,"execute_aql",&json!({"query":aql})).unwrap(),diff);
    let swapped=coverage::differential_slice(&store,&map,"pass","failed",&seed,8,50).unwrap();
    assert_eq!(swapped["static_slice"],diff["static_slice"]);
    assert_eq!(swapped["assertion_comparison"]["rows"],json!([{"contract_id":"cleanup-obligation",
        "left":"not_recorded","right":"failed","comparison":"right_only_recorded"}]));
    for run in ["partial","lost","sat","failed"] {
        assert!(coverage::differential_slice(&store,&map,"failed",run,&seed,8,50).is_err());
    }
    let auto=coverage::investigate_failure_auto(&store,&map,"failed",3,8,50,262144).unwrap();
    assert_eq!(auto["status"],"ranked");
    assert_eq!(auto["candidate_count"],1);
    assert_eq!(auto["selected_count"],1);
    assert_eq!(auto["seeds"][0]["seed"]["semantic_id"],seed);
    assert_eq!(auto["seeds"][0]["ranking"]["ochiai"],1.0);
    let locations=auto["seeds"][0]["static_slice"]["statement_locations"].as_array().unwrap();
    assert!(!locations.is_empty());
    assert_eq!(auto["statements"].as_object().unwrap().len(),locations.len());
    for loc in locations { assert!(auto["statements"].get(loc.as_str().unwrap()).is_some()); }
    assert!(auto["seeds"][0]["static_slice"].get("statements").is_none());
    let args=json!({"map_id":map,"run_id":"failed","max_seeds":3,"depth":8,"limit":50,"max_bytes":262144});
    assert_eq!(mcp::call_tool(&store,None,"atto_index_investigate_failure_auto",&args).unwrap(),auto);
    let aql=format!("call atto_index_investigate_failure_auto\nmap_id = \"{map}\"\nrun_id = \"failed\"\nmax_seeds = 3\ndepth = 8\nlimit = 50\nmax_bytes = 262144");
    assert_eq!(mcp::call_tool(&store,None,"execute_aql",&json!({"query":aql})).unwrap(),auto);
    let small=coverage::investigate_failure_auto(&store,&map,"failed",3,8,50,4096).unwrap();
    assert!(serde_json::to_vec(&small).unwrap().len()<=4096);
    assert_eq!(small["candidate_count"],1);
    if small["selected_count"]==0 {
        assert_eq!(small["budget_truncated"],true);
        assert_eq!(small["omitted_candidates"],1);
        assert_eq!(small["statements"],json!({}));
    }
    for run in ["partial","lost","sat"] {
        let excluded=coverage::investigate_failure_auto(&store,&map,run,3,8,50,262144).unwrap();
        assert_eq!(excluded["status"],"target_not_in_diagnostic_cohort");
        assert_eq!(excluded["selected_count"],0);
    }
    assert!(coverage::investigate_failure_auto(&store,&map,"pass",3,8,50,262144).is_err());
    assert!(coverage::investigate_failure_auto(&store,&map,"failed",6,8,50,262144).is_err());
    assert!(coverage::investigate_failure_auto(&store,&map,"failed",3,8,50,4095).is_err());
    // Add a second observed mapped candidate with passing hits. Reopen the
    // runtime attachment through a new read transaction; the static digest is unchanged.
    let writer=rusqlite::Connection::open(root.join("runtime.sqlite")).unwrap();
    writer.execute("INSERT INTO cov_hits VALUES ('failed',?1,1,1)",[&map]).unwrap();
    drop(writer);
    let multi=coverage::investigate_failure_auto(&store,&map,"failed",3,8,50,262144).unwrap();
    assert_eq!(multi["candidate_count"],2);
    assert_eq!(multi["selected_count"],2);
    assert_eq!(multi["seeds"][0]["seed"]["semantic_id"],seed);
    assert_eq!(multi["seeds"][1]["seed"]["semantic_id"],key(16));
    assert!(multi["seeds"][0]["ranking"]["ochiai"].as_f64().unwrap()>multi["seeds"][1]["ranking"]["ochiai"].as_f64().unwrap());
    let all_locations:std::collections::BTreeSet<&str>=multi["seeds"].as_array().unwrap().iter()
        .flat_map(|s|s["static_slice"]["statement_locations"].as_array().unwrap())
        .map(|v|v.as_str().unwrap()).collect();
    assert_eq!(multi["statements"].as_object().unwrap().len(),all_locations.len());
    let one=coverage::investigate_failure_auto(&store,&map,"failed",1,8,50,262144).unwrap();
    assert_eq!(one["selected_count"],1);
    assert_eq!(one["omitted_candidates"],1);
    assert_eq!(one["budget_truncated"],false);
    assert!(store.conn.is_autocommit());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
