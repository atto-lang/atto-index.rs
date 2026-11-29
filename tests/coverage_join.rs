use atto_index::{Index,Delta,Unit,Node};
use rusqlite::{Connection,params};
use std::{path::PathBuf,sync::atomic::{AtomicUsize,Ordering}};
static NEXT:AtomicUsize=AtomicUsize::new(0);
struct Temp(PathBuf);
impl Temp {fn new()->Self{let p=std::env::temp_dir().join(format!("atto-index-cov-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&p).unwrap();Self(p)}}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn update(index:&mut Index,generation:i64,fingerprint:&str){
    index.apply(&Delta{schema:1,config:"cfg".into(),base_generation:generation,deleted:vec![],units:vec![
        Unit{id:"unit".into(),fingerprint:fingerprint.into(),dependencies:vec![],edges:vec![],nodes:vec![
            Node{id:"err".into(),name:"failure".into(),kind:"region".into(),evidence:"compiler".into()}
        ]}
    ]}).unwrap();
}
#[test]
fn join_requires_bound_manifest_and_preserves_unmapped_gaps(){
    let t=Temp::new();let sp=t.0.join("static.sqlite");let rp=t.0.join("runtime.sqlite");
    let mut index=Index::initialize(&sp,"cfg").unwrap();update(&mut index,0,"v1");
    let digest=index.coverage_manifest().unwrap();
    assert_eq!(digest,format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(br#"{"config":"cfg","units":[["unit","v1"]]}"#)));
    let db=Connection::open(&rp).unwrap();
    // Exact versioned producer schema, vendored for consumer compatibility tests.
    db.execute_batch(include_str!("fixtures/coverage_v1.sql")).unwrap();
    let map="a".repeat(64);let stale="b".repeat(64);let missing="c".repeat(64);
    for (id,binding) in [(&map,Some(&digest)),(&stale,Some(&stale)),(&missing,None)] {
        let payload=serde_json::json!({"build":{"static_manifest_sha256":binding}}).to_string();
        db.execute("INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux','tree',3)",params![id,payload]).unwrap();
        for (i,site) in ["err","orphan","hit"].iter().enumerate(){
            db.execute("INSERT INTO cov_sites VALUES (?1,?2,?3,'error','f','f.atto',1,1)",params![id,i as i64,site]).unwrap();
        }
    }
    db.execute("INSERT INTO cov_runs VALUES ('pass',?1,'test',1,1,'0','fingerprint')",[&map]).unwrap();
    db.execute("INSERT INTO cov_hits VALUES ('pass',?1,2,1)",[&map]).unwrap();
    db.execute("INSERT INTO cov_runs VALUES ('fail',?1,'test2',1,0,'0','fingerprint2')",[&map]).unwrap();
    db.execute("INSERT INTO cov_hits VALUES ('fail',?1,0,1)",[&map]).unwrap();
    drop(db);
    assert!(index.coverage_gaps(&map,-1,10).is_err());
    index.open_runtime(&rp).unwrap();
    assert!(index.coverage_gaps(&stale,-1,10).is_err());
    assert!(index.coverage_gaps(&missing,-1,10).is_err());
    let first=index.coverage_gaps(&map,-1,1).unwrap();
    assert_eq!(first["gaps"][0]["mapping"],"matched");
    assert_eq!(first["truncated"],true);
    assert_eq!(first["eligible_runs"],1);
    let second=index.coverage_gaps(&map,first["next_after"].as_i64().unwrap(),10).unwrap();
    assert_eq!(second["gaps"].as_array().unwrap().len(),1);
    assert_eq!(second["gaps"][0]["mapping"],"unmapped");
    assert_eq!(second["truncated"],false);
    let response=atto_index::mcp::dispatch(&mut index,serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"index_coverage_gaps","arguments":{"map_id":map}}})).unwrap();
    assert!(response["result"].get("isError").is_none());
    update(&mut index,1,"v2");
    assert!(index.coverage_gaps(&map,-1,10).is_err());
}
