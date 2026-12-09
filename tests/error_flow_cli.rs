//! Exercise the operator-local publication lane and the read-only CLI facade.
use atto_index::{facts::Unit, ingest::replace_unit, store::Store, update::hex_sha256};
use serde_json::{json, Value};
use std::{path::PathBuf, process::{Command, Output}};

struct Temp(PathBuf);
impl Drop for Temp { fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);} }
fn run(args:&[&str])->Output{
    Command::new(env!("CARGO_BIN_EXE_atto-index")).args(args).output().unwrap()
}
fn result(out:Output)->Value{
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn operator_publish_and_snapshot_pinned_cli_queries(){
    let temp=Temp(std::env::temp_dir().join(format!("atto-error-cli-{}-{}",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
    std::fs::create_dir(&temp.0).unwrap();
    let db=temp.0.join("index.sqlite");
    let req=temp.0.join("request.json");
    let sites=temp.0.join("sites.tsv");
    let calls=temp.0.join("calls.tsv");
    std::fs::write(&sites,include_bytes!("fixtures/error-calls-sites-v1.tsv")).unwrap();
    std::fs::write(&calls,include_bytes!("fixtures/error-calls-v1.tsv")).unwrap();
    let path="src/calls.atto";let source="fixture\n";
    let mut store=Store::open(&db).unwrap();
    let unit=Unit{path:path.into(),sha256:hex_sha256(source.as_bytes()),compiler:"test".into(),
        compiler_version:"1".into(),compiler_git_sha:None,outcome:"accepted".into(),
        diagnostic:None,lines:1,records:vec![]};
    replace_unit(&mut store,&unit,Some(source),8,0).unwrap();
    let generation=store.generation().unwrap().to_string();
    drop(store);
    let db=db.to_str().unwrap();let req=req.to_str().unwrap();
    let sites=sites.to_str().unwrap();let calls=calls.to_str().unwrap();
    let publish=["error-flow","publish",db,path,"COMPATIBILITY",&generation,"none",sites,calls];
    let p=result(run(&publish));
    assert_eq!(p["status"],"PARTIAL");
    assert_eq!(p["proof_available"],false);
    assert!(!run(&publish).status.success()); // stale writer
    let mut args=json!({"op":"snapshot","unit":path,"profile":"COMPATIBILITY"});
    std::fs::write(req,args.to_string()).unwrap();
    let query=["error-flow","query",db,req];
    let snap=result(run(&query));
    assert_eq!(snap["graph_sha256"],p["graph_sha256"]);
    args["op"]=json!("sites");args["generation"]=snap["generation"].clone();
    args["graph_sha256"]=snap["graph_sha256"].clone();args["limit"]=json!(1);
    std::fs::write(req,args.to_string()).unwrap();
    let page=result(run(&query));
    assert_eq!(page["data"]["next_offset"],1);
    assert_eq!(page["unknown_remainder"],true);

    // The exact declaration key comes from the pinned parent inventory.
    let root=page["data"]["items"][0]["key"].clone();
    let wire_path=temp.0.join("path.tsv");
    let graph=snap["graph_sha256"].as_str().unwrap();
    let wire=format!("atto-path-outcomes-v1\t{graph}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tSTEP\t1\t2\nN\t1\tRETURN\nN\t2\tTHROW\t1\t3\nN\t3\tPROPAGATE\nZ\t4\t4\n");
    std::fs::write(&wire_path,&wire).unwrap();
    let mut path_args=json!({"op":"path_snapshot","unit":path,"profile":"COMPATIBILITY",
        "generation":snap["generation"],"graph_sha256":graph,"site":root,"boundary":"CLOSED"});
    std::fs::write(req,path_args.to_string()).unwrap();
    assert_eq!(result(run(&query))["status"],"MISSING");
    let mut publication=path_args.clone();
    publication.as_object_mut().unwrap().remove("op");
    publication["prior_wire_sha256"]=Value::Null;
    std::fs::write(req,publication.to_string()).unwrap();
    let publish_path=["error-flow","publish-path",db,req,wire_path.to_str().unwrap()];
    let attached=result(run(&publish_path));
    assert_eq!(attached["wire_sha256"],hex_sha256(wire.as_bytes()));
    assert_eq!(attached["proof_available"],false);
    assert!(!run(&publish_path).status.success());
    publication["prior_wire_sha256"]=attached["wire_sha256"].clone();
    std::fs::write(req,publication.to_string()).unwrap();
    assert_eq!(result(run(&publish_path))["changed"],false);
    std::fs::write(req,path_args.to_string()).unwrap();
    assert_eq!(result(run(&query))["wire_sha256"],attached["wire_sha256"]);
    path_args["op"]=json!("path_summary");
    path_args["wire_sha256"]=attached["wire_sha256"].clone();
    std::fs::write(req,path_args.to_string()).unwrap();
    let summary=result(run(&query));
    for k in ["happy_return","return_after_failure","forbidden_escape","unknown_remainder"]{
        assert_eq!(summary["data"][k],true,"{k}");
    }
    assert_eq!(summary["proof_available"],false);
    let reader=Store::open_readonly(std::path::Path::new(db)).unwrap();
    assert_eq!(atto_index::mcp::call_tool(&reader,None,atto_index::error_query::TOOL,&path_args).unwrap(),summary);
    assert!(atto_index::mcp::call_tool(&reader,None,atto_index::error_query::TOOL,&publication).is_err());
    drop(reader);
    path_args["op"]=json!("path_witnesses");
    path_args["max_nodes"]=json!(2);
    std::fs::write(req,path_args.to_string()).unwrap();
    let witnesses=result(run(&query));
    assert_eq!(witnesses["data"]["exhaustive_paths"],false);
    let items=witnesses["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(),3);
    let long=items.iter().find(|v|v["outcome"]=="FORBIDDEN_ESCAPE").unwrap();
    assert_eq!(long["nodes"],Value::Null);
    assert_eq!(long["witness_omitted_for_budget"],true);
    path_args["max_nodes"]=json!(128);
    std::fs::write(req,path_args.to_string()).unwrap();
    let witnesses=result(run(&query));
    let items=witnesses["data"]["items"].as_array().unwrap();
    let long=items.iter().find(|v|v["outcome"]=="FORBIDDEN_ESCAPE").unwrap();
    assert_eq!(long["nodes"],json!([0,2,3]));
    assert_eq!(long["recoverable_events"],json!([{"node":2,"channel":"THROW"}]));
    path_args["op"]=json!("path_channel_witnesses");
    std::fs::write(req,path_args.to_string()).unwrap();
    let channel=result(run(&query));
    assert_eq!(channel["data"]["discharge"],"UNKNOWN");
    let items=channel["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(),3);
    let escape=items.iter().find(|v|v["outcome"]=="FORBIDDEN_ESCAPE").unwrap();
    assert_eq!(escape["channels"],json!(["THROW"]));
    assert_eq!(escape["nodes"],json!([0,2,3]));
    let reader=Store::open_readonly(std::path::Path::new(db)).unwrap();
    assert_eq!(atto_index::mcp::call_tool(&reader,None,atto_index::error_query::TOOL,&path_args).unwrap(),channel);
    drop(reader);
    // Local publication, then read-only discovery and witness query.
    let obligation_path=temp.0.join("obligations.tsv");
    let nominal="a".repeat(64);
    let child_wire=format!("atto-error-obligations-v1\t{}\tPARTIAL\nS\t0\t2\t{nominal}\nA\t3\tTRANSFER\t0\nZ\t1\t1\n",attached["wire_sha256"].as_str().unwrap());
    std::fs::write(&obligation_path,&child_wire).unwrap();
    let mut obligation_args=json!({"op":"obligation_snapshot","unit":path,"profile":"COMPATIBILITY",
        "generation":snap["generation"],"graph_sha256":graph,"site":path_args["site"],"boundary":"CLOSED",
        "path_sha256":attached["wire_sha256"]});
    std::fs::write(req,obligation_args.to_string()).unwrap();
    assert_eq!(result(run(&query))["status"],"MISSING");
    let mut obligation_publication=obligation_args.clone();
    obligation_publication.as_object_mut().unwrap().remove("op");
    obligation_publication["prior_wire_sha256"]=Value::Null;
    std::fs::write(req,obligation_publication.to_string()).unwrap();
    let publish_child=["error-flow","publish-obligations",db,req,obligation_path.to_str().unwrap()];
    let child=result(run(&publish_child));
    assert_eq!(child["wire_sha256"],hex_sha256(child_wire.as_bytes()));
    assert!(!run(&publish_child).status.success());
    std::fs::write(req,obligation_args.to_string()).unwrap();
    let child_snapshot=result(run(&query));
    assert_eq!(child_snapshot["data"]["slots"][0]["event_node"],2);
    obligation_args["op"]=json!("obligation_witnesses");
    obligation_args["wire_sha256"]=child["wire_sha256"].clone();
    std::fs::write(req,obligation_args.to_string()).unwrap();
    let witnesses=result(run(&query));
    assert_eq!(witnesses["proof_available"],false);
    let found=witnesses["data"]["items"].as_array().unwrap().iter()
        .find(|v|v["finding"]=="ClosedTransfer").unwrap();
    assert_eq!(found["slot"],0);assert_eq!(found["nodes"],json!([0,2,3]));
    let reader=Store::open_readonly(std::path::Path::new(db)).unwrap();
    assert_eq!(atto_index::mcp::call_tool(&reader,None,atto_index::error_query::TOOL,&obligation_args).unwrap(),witnesses);
    assert!(atto_index::mcp::call_tool(&reader,None,atto_index::error_query::TOOL,&obligation_publication).is_err());
    drop(reader);
    obligation_args["path_sha256"]=json!("0".repeat(64));
    std::fs::write(req,obligation_args.to_string()).unwrap();
    assert!(!run(&query).status.success());
    path_args["op"]=json!("path_event_witnesses");
    path_args["event_node"]=json!(2);
    std::fs::write(req,path_args.to_string()).unwrap();
    let event=result(run(&query));
    assert_eq!(event["data"]["identity"],"WIRE_LOCAL_EVENT_NODE");
    assert_eq!(event["data"]["discharge"],"UNKNOWN");
    let items=event["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(),2);
    assert!(items.iter().any(|v|v["outcome"]=="FORBIDDEN_ESCAPE"));
    assert!(items.iter().any(|v|v["outcome"]=="RETURN_AFTER_FAILURE"));
    let reader=Store::open_readonly(std::path::Path::new(db)).unwrap();
    assert_eq!(atto_index::mcp::call_tool(&reader,None,atto_index::error_query::TOOL,&path_args).unwrap(),event);
    drop(reader);
    path_args["event_node"]=json!(1);
    std::fs::write(req,path_args.to_string()).unwrap();
    assert!(!run(&query).status.success()); // terminal is not an error origin
    path_args["event_node"]=json!(2);
    path_args["wire_sha256"]=json!("0".repeat(64));
    std::fs::write(req,path_args.to_string()).unwrap();
    assert!(!run(&query).status.success());
    path_args["wire_sha256"]=attached["wire_sha256"].clone();
    path_args["max_nodes"]=json!(129);
    std::fs::write(req,path_args.to_string()).unwrap();
    assert!(!run(&query).status.success());
    args["graph_sha256"]=json!("0".repeat(64));
    std::fs::write(req,args.to_string()).unwrap();
    assert!(!run(&query).status.success());
    std::fs::write(req,vec![b' ';65537]).unwrap();
    assert!(!run(&query).status.success());
    assert!(!run(&["error-flow","query",db,req,"--repo","other"]).status.success());
    assert!(!run(&["error-flow","anything",db]).status.success());
}
