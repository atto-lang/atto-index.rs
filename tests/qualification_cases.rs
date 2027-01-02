mod qualification_context;
use qualification_context::{workspace,SCENARIOS};
use atto_index::{store::Store,mcp};
use serde_json::{json,Value};

#[test]
fn debugging_case_matrix() {
    let mut db=Store::open_memory().unwrap();
    let map=workspace(&mut db);
    let mut corpus=Vec::new();
    for (i,(actor,code)) in SCENARIOS.iter().enumerate() {
        let file=format!("{actor}.atto");
        let target=format!("{file}::receive");
        let at=format!("{file}:4");
        let seed=json!({"map_id":map,"run_id":format!("fail-{actor}"),"semantic_id":format!("{target}/site/0")});
        let prepared=qualification_context::prepared(&file,actor,code,i/2,i%2);
        let baseline=json!({"file":file,"source":prepared.source,"facts":prepared.unit.records,
            "runtime":[{"run":format!("fail-{actor}"),"test":format!("test-fail-{actor}"),"site":seed["semantic_id"],"passed":false,"failed_assertion":"outcome"},
                       {"run":format!("pass-{actor}"),"test":format!("test-pass-{actor}"),"site":seed["semantic_id"],"passed":true}]});
        let cases=[
            ("Which file emits this diagnostic?","diagnostics",json!({"code":code}),"/items/0/unit",json!(file)),
            ("Which code is emitted here?","diagnostics",json!({"unit":file,"line":4}),"/items/0/code",json!(code)),
            ("Who can send to this receiver?","callers",json!({"target":target}),"/edges/0/from_key",json!(format!("{file}::dispatch"))),
            ("Which handler receives the send?","callees",json!({"target":format!("{file}::dispatch")}),"/edges/0/to_key",json!(target)),
            ("Which condition gates this line?","conditions",json!({"at":at}),"/conditions/0/condition",json!("pending")),
            ("What explicit effect does the handler have?","effects",json!({"target":target}),"/direct/0/effect",json!("suspend")),
            ("Which line reads the flag?","references",json!({"target":format!("{file}::pending")}),"/references/0/line",json!(4)),
            ("How was the value derived?","related",json!({"target":format!("{file}::copy"),"direction":"up"}),"/related/0/first_edge",json!("COPIED_FROM")),
            ("Which actor has the shared diagnostic in this package and namespace?","diagnostics",json!({"package":format!("org.test.p{}@1",i/2),"namespace":format!("ns{}",i%2),"code":"E_SHARED"}),"/items/0/actor",json!(actor)),
            ("Which actor owns the observed failure?","incident",seed.clone(),"/function/owner",json!(format!("actor:{actor}"))),
            ("Which passing test also hit the failed site?","incident",seed.clone(),"/observed_tests/1/test_id",json!(format!("test-pass-{actor}"))),
            ("Which recorded assertion failed?","investigate_failure",seed,"/seed_assertions/0/contract_id",json!("outcome")),
        ];
        for (question,name,args,pointer,answer) in cases {
            let tool=format!("atto_index_{name}");
            let result=mcp::call_tool(&db,None,&tool,&args).unwrap_or_else(|e|panic!("{question} {actor}: {e}"));
            assert_eq!(result.pointer(pointer),Some(&answer),"{actor} {question} {result}");
            corpus.push(json!({"id":corpus.len()+1,"scenario":actor,"question":question,"tool":tool,
                "arguments":args,"baseline":baseline,"pointer":pointer,"expected":answer,"result":result}));
        }
    }
    assert_eq!(corpus.len(),120);
    println!("ATTO_CASES {}",json!({"checked":corpus.len(),"templates":12,"domains":SCENARIOS.len()}));
    if let Some(path)=std::env::var_os("ATTO_CASE_OUTPUT") {
        std::fs::write(path,serde_json::to_vec(&corpus).unwrap()).unwrap();
    }
}

#[test]
fn incidents_fail_closed_and_keep_separate_evidence() {
    let mut db=Store::open_memory().unwrap();
    let map=workspace(&mut db);
    let args=json!({"map_id":map,"run_id":"fail-Payments","semantic_id":"Payments.atto::receive/site/0"});
    let run=|a:&Value| mcp::call_tool(&db,None,"atto_index_incident",a);
    let info=run(&args).unwrap();
    assert_eq!(info["candidate_callers"]["edges"][0]["call_kind"],"send");
    assert_eq!(info["causality_established"],false);
    assert_eq!(info["evidence"]["seed_assertions"][0]["passed"],false);
    assert_eq!(info["observed_tests"][1]["passed"],true);
    assert_eq!(info["function"]["fact_sha256"].as_str().unwrap().len(),64);
    for sql in [
        "UPDATE runtime.cov_index_maps_v1 SET static_manifest_sha256='stale'",
        "UPDATE runtime.cov_sites SET column_no=99",
        "UPDATE runtime.cov_runs SET lost_events='1'",
        "UPDATE runtime.cov_runs SET complete=0",
        "UPDATE runtime.cov_hits SET count=0",
        "INSERT INTO runtime.cov_hits SELECT * FROM runtime.cov_hits",
        "INSERT INTO runtime.cov_runs SELECT map_id,run_id,test_id,passed,0,lost_events FROM runtime.cov_runs WHERE run_id='pass-Payments'",
        "INSERT INTO runtime.cov_hits SELECT map_id,ordinal,run_id,0 FROM runtime.cov_hits WHERE run_id='pass-Payments'",
    ] {
        db.conn.execute_batch("SAVEPOINT example").unwrap();
        db.conn.execute(sql,[]).unwrap();
        assert!(run(&args).is_err(),"{sql}");
        db.conn.execute_batch("ROLLBACK TO example; RELEASE example").unwrap();
    }
    let mut other=args.clone();
    other["run_id"]=json!("fail-Router");
    assert!(run(&other).is_err());
    other["run_id"]=json!("pass-Payments");
    assert!(run(&other).is_err());
}
