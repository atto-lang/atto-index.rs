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
    args["graph_sha256"]=json!("0".repeat(64));
    std::fs::write(req,args.to_string()).unwrap();
    assert!(!run(&query).status.success());
    std::fs::write(req,vec![b' ';65537]).unwrap();
    assert!(!run(&query).status.success());
    assert!(!run(&["error-flow","query",db,req,"--repo","other"]).status.success());
    assert!(!run(&["error-flow","anything",db]).status.success());
}
