use atto_index::*;
use std::{path::PathBuf, sync::atomic::{AtomicU64, Ordering}};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir=std::env::temp_dir().join(format!("atto-index-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap(); Self(dir)
    }
    fn db(&self)->PathBuf { self.0.join("index.db") }
}
impl Drop for Temp {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn unit(id:&str, hash:&str)->Unit {
    Unit{id:id.into(),fingerprint:hash.into(),dependencies:vec![],nodes:vec![Node{id:id.into(),kind:"function".into(),name:id.into(),evidence:"test:1".into()}],edges:vec![]}
}
fn dependent(hash:&str)->Unit {
    let mut u=unit("caller",&format!("caller-{hash}"));
    u.dependencies.push(Dependency{target:"callee".into(),fingerprint:hash.into()});
    u.edges.push(Edge{source:"caller".into(),target:"callee".into(),kind:"CALLS".into(),certainty:"MAY".into(),evidence:"test:2".into()});
    u
}
fn delta(base:i64,units:Vec<Unit>,deleted:Vec<&str>)->Delta {
    Delta{schema:1,config:"test".into(),base_generation:base,units,deleted:deleted.into_iter().map(str::to_owned).collect()}
}
#[test] fn incremental_update_and_dependency_rollback() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    assert_eq!(i.apply(&delta(0,vec![unit("callee","v1"),dependent("v1"),unit("unrelated","u")],vec![])).unwrap(),1);
    assert!(i.apply(&delta(1,vec![unit("callee","v2")],vec![])).is_err());
    assert_eq!(i.status().unwrap().generation,1);
    assert_eq!(i.paths("caller","callee","CALLS",8,100,false).unwrap().paths.len(),1);
    assert_eq!(i.apply(&delta(1,vec![unit("callee","v2"),dependent("v2")],vec![])).unwrap(),2);
    assert_eq!(i.find("unrelated",10).unwrap().len(),1);
    assert_eq!(i.apply(&delta(2,vec![],vec![])).unwrap(),2);
    assert!(i.apply(&delta(1,vec![],vec![])).is_err());
}
#[test] fn deletion_and_dangling_edge_rejected() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    i.apply(&delta(0,vec![unit("callee","v1"),dependent("v1")],vec![])).unwrap();
    assert!(i.apply(&delta(1,vec![],vec!["callee"])).is_err());
    assert_eq!(i.status().unwrap().generation,1);
    let mut broken=unit("caller","v2");
    broken.edges=dependent("v1").edges;
    assert!(i.apply(&delta(1,vec![broken],vec!["callee"])).is_err());
    assert_eq!(i.apply(&delta(1,vec![],vec!["caller","callee"])).unwrap(),2);
    assert!(i.find("caller",10).unwrap().is_empty());
}
#[test] fn reverse_paths_and_budget() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    i.apply(&delta(0,vec![unit("callee","v1"),dependent("v1")],vec![])).unwrap();
    let mut reader=Index::open(&t.db(),false).unwrap();
    let p=reader.paths("callee","caller","CALLS",1,1,true).unwrap();
    assert_eq!(p.paths.len(),1); assert_eq!(p.paths[0][0].source,"caller");
    assert!(reader.paths("callee","absent","CALLS",1,1,true).is_err());
    assert!(reader.apply(&delta(1,vec![unit("extra","v")],vec![])).is_err());
    assert!(Index::initialize(&t.db(),"different").is_err());
}
#[test] fn duplicate_ids_are_atomic() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    let mut u=unit("b","v"); u.nodes[0].id="a".into();
    assert!(i.apply(&delta(0,vec![unit("a","v"),u],vec![])).is_err());
    assert_eq!(i.status().unwrap().generation,0);
    assert!(i.find("a",10).unwrap().is_empty());
}

#[test] fn reverse_dependency_plan_handles_cycles_and_limits() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    let mut a=unit("a","a1"); let mut b=unit("b","b1"); let mut c=unit("c","c1");
    a.dependencies.push(Dependency{target:"b".into(),fingerprint:"b1".into()});
    b.dependencies.push(Dependency{target:"a".into(),fingerprint:"a1".into()});
    c.dependencies.push(Dependency{target:"b".into(),fingerprint:"b1".into()});
    i.apply(&delta(0,vec![a,b,c,unit("unrelated","u1")],vec![])).unwrap();
    let plan=i.affected(&["a".into()],10).unwrap();
    assert_eq!(plan.units,vec!["a","b","c"]); assert!(!plan.truncated);
    assert_eq!(plan.snapshot.generation,1);
    assert!(i.affected(&["a".into()],2).unwrap().truncated);
}
#[test] fn unrelated_rows_are_not_rewritten_and_reader_snapshot_survives() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    i.apply(&delta(0,vec![unit("a","v1"),unit("unrelated","u1")],vec![])).unwrap();
    let reader=rusqlite::Connection::open(t.db()).unwrap();
    // A trigger makes any attempted deletion/replacement of the unrelated
    // unit fail. This is stronger than comparing row IDs (which can be reused).
    reader.execute_batch("CREATE TRIGGER guard_unrelated BEFORE DELETE ON units WHEN OLD.id='unrelated' BEGIN SELECT RAISE(ABORT,'unrelated rewrite'); END; BEGIN;").unwrap();
    let read_gen=||reader.query_row("SELECT generation FROM meta",[],|r|r.get::<_,i64>(0)).unwrap();
    assert_eq!(read_gen(),1);
    i.apply(&delta(1,vec![unit("a","v2")],vec![])).unwrap();
    assert_eq!(read_gen(),1);
    reader.execute_batch("COMMIT").unwrap();
    assert_eq!(read_gen(),2);
}

#[test] fn related_and_mcp_are_read_only_and_bounded() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    i.apply(&delta(0,vec![unit("callee","v1"),dependent("v1")],vec![])).unwrap();
    let mut reader=Index::open(&t.db(),false).unwrap();
    let related=reader.related("callee","CALLS",4,100,true).unwrap();
    assert_eq!(related.edges.len(),1);
    assert_eq!(related.edges[0].source,"caller");
    assert!(!related.truncated);
    use serde_json::json;
    let result=atto_index::mcp::dispatch(&mut reader,json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"index_related","arguments":{"root":"callee","kind":"CALLS","reverse":true}}})).unwrap();
    let payload:serde_json::Value=serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["edges"][0]["source"],"caller");
    let denied=atto_index::mcp::dispatch(&mut reader,json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"apply","arguments":{}}})).unwrap();
    assert_eq!(denied["result"]["isError"],true);
    assert!(atto_index::mcp::dispatch(&mut reader,json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
}

#[test] fn freshness_uses_complete_manifest_and_never_writes() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    i.apply(&delta(0,vec![unit("a","a1"),unit("b","b1")],vec![])).unwrap();
    let mut reader=Index::open(&t.db(),false).unwrap();
    let dep=|id:&str,h:&str|Dependency{target:id.into(),fingerprint:h.into()};
    let mut m=Manifest{config:"test".into(),units:vec![dep("a","a1"),dep("b","b1")]};
    assert!(reader.freshness(&m).unwrap().matches_manifest);
    m.units=vec![dep("a","a2"),dep("c","c1")];
    let f=reader.freshness(&m).unwrap();
    assert!(!f.matches_manifest); assert!(f.config_matches);
    assert_eq!(f.changed,vec!["a"]); assert_eq!(f.added,vec!["c"]); assert_eq!(f.removed,vec!["b"]);
    assert_eq!(f.snapshot.generation,1);
    m.units.push(dep("c","c2")); assert!(reader.freshness(&m).is_err());
    assert_eq!(reader.status().unwrap().generation,1);
}
#[test] fn exact_name_snapshot_reports_truncation() {
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    let mut a=unit("a","a1"); let mut b=unit("b","b1");
    a.nodes[0].name="same".into(); b.nodes[0].name="same".into();
    i.apply(&delta(0,vec![a,b],vec![])).unwrap();
    let f=i.find_snapshot("same",1).unwrap();
    assert_eq!(f.snapshot.generation,1); assert!(f.truncated); assert_eq!(f.nodes.len(),1);
    assert!(!i.find_snapshot("same",2).unwrap().truncated);
}

#[test] fn local_mcp_stdio_process_handshake_and_queries() {
    use std::io::Write;
    use std::process::{Command,Stdio};
    use serde_json::{json,Value};
    let t=Temp::new(); let mut i=Index::initialize(&t.db(),"test").unwrap();
    i.apply(&delta(0,vec![unit("callee","v1"),dependent("v1")],vec![])).unwrap();
    let mut child=Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .arg("mcp").arg(t.db()).stdin(Stdio::piped()).stdout(Stdio::piped())
        .stderr(Stdio::piped()).spawn().unwrap();
    let requests=[
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"index_related","arguments":{"root":"callee","kind":"CALLS","reverse":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"index_find","arguments":{"name":"callee","limit":0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"apply","arguments":{}}}),
    ];
    {
        let mut input=child.stdin.take().unwrap();
        for req in requests {writeln!(input,"{}",req).unwrap();}
        writeln!(input,"not-json").unwrap();
    }
    let output=child.wait_with_output().unwrap();
    assert!(output.status.success(),"{:?}",output.stderr);
    let responses:Vec<Value>=String::from_utf8(output.stdout).unwrap().lines()
        .map(|line|serde_json::from_str(line).unwrap()).collect();
    assert_eq!(responses.len(),6);
    assert_eq!(responses[0]["result"]["protocolVersion"],"2025-03-26");
    assert_eq!(responses[1]["result"]["tools"].as_array().unwrap().len(),5);
    let payload:Value=serde_json::from_str(responses[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["snapshot"]["generation"],1);
    assert_eq!(payload["edges"][0]["source"],"caller");
    assert_eq!(responses[3]["result"]["isError"],true);
    assert_eq!(responses[4]["result"]["isError"],true);
    assert_eq!(responses[5]["error"]["code"],-32700);
    assert_eq!(i.status().unwrap().generation,1);
}
