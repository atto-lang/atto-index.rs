use atto_index::*;
use std::{path::PathBuf,sync::atomic::{AtomicU64,Ordering}};
static NEXT: AtomicU64=AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new()->Self {
        let p=std::env::temp_dir().join(format!("atto-slice-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&p).unwrap(); Self(p)
    }
}
impl Drop for Temp {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn edge(source:&str,target:&str,kind:&str)->Edge {
    Edge{source:source.into(),target:target.into(),kind:kind.into(),certainty:"MAY".into(),evidence:"fixture:1".into()}
}
fn seed(t:&Temp)->Index {
    let mut i=Index::initialize(&t.0.join("index.db"),"fixture").unwrap();
    let nodes=["raw","normalized","payload","predicate","unrelated"].iter().map(|id|
        Node{id:(*id).into(),kind:"value".into(),name:(*id).into(),evidence:"fixture:1".into()}).collect();
    let edges=vec![edge("payload","normalized","DERIVED_FROM"),
        edge("normalized","raw","DERIVED_FROM"),edge("raw","normalized","DERIVED_FROM"),
        edge("payload","predicate","CONTROLLED_BY"),edge("payload","unrelated","SAME_TYPE_AS")];
    i.apply(&Delta{schema:1,config:"fixture".into(),base_generation:0,units:vec![Unit{
        id:"module".into(),fingerprint:"v1".into(),dependencies:vec![],nodes,edges}],deleted:vec![]}).unwrap();
    i
}
#[test] fn multi_kind_lineage_and_cycles() {
    let t=Temp::new();let mut i=seed(&t);
    let kinds=["DERIVED_FROM".into(),"CONTROLLED_BY".into()];
    let s=i.graph_slice("payload",&kinds,Direction::Forward,8,20,100).unwrap();
    let ids:Vec<_>=s.nodes.iter().map(|n|n.id.as_str()).collect();
    assert_eq!(ids,vec!["normalized","payload","predicate","raw"]);
    assert_eq!(s.edges.len(),4);
    assert!(!s.truncated);assert_eq!(s.snapshot.generation,1);
    assert!(s.edges.iter().all(|e|e.certainty=="MAY"));
}
#[test] fn reverse_and_both_preserve_original_edge_direction() {
    let t=Temp::new();let mut i=seed(&t);
    let kinds=["DERIVED_FROM".into()];
    let s=i.graph_slice("raw",&kinds,Direction::Backward,8,20,100).unwrap();
    assert_eq!(s.nodes.len(),3);
    assert!(s.edges.iter().any(|e|e.source=="payload" && e.target=="normalized"));
    let s=i.graph_slice("normalized",&kinds,Direction::Both,8,20,100).unwrap();
    assert_eq!(s.nodes.len(),3);assert_eq!(s.edges.len(),3);
}
#[test] fn limits_and_unknown_root_are_explicit() {
    let t=Temp::new();let mut i=seed(&t);
    let kinds=["DERIVED_FROM".into()];
    let s=i.graph_slice("payload",&kinds,Direction::Forward,1,20,100).unwrap();
    assert!(s.truncated);assert_eq!(s.nodes.len(),2);
    let s=i.graph_slice("payload",&kinds,Direction::Forward,8,1,100).unwrap();
    assert!(s.truncated);assert_eq!(s.nodes.len(),1);assert!(s.edges.is_empty());
    let s=i.graph_slice("payload",&kinds,Direction::Forward,8,20,1).unwrap();
    assert!(s.truncated);assert_eq!(s.examined_edges,1);
    assert!(i.graph_slice("missing",&kinds,Direction::Both,8,20,100).is_err());
    assert!(i.graph_slice("raw",&[],Direction::Both,8,20,100).is_err());
}

#[test] fn mcp_slice_has_bounded_typed_arguments() {
    use serde_json::json;
    let t=Temp::new();let mut i=seed(&t);
    let r=mcp::dispatch(&mut i,json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
    assert!(r["result"]["tools"].as_array().unwrap().iter().any(|t|t["name"]=="index_slice"));
    let call=|i:&mut Index,args|mcp::dispatch(i,json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"index_slice","arguments":args}})).unwrap();
    let r=call(&mut i,json!({"root":"payload","kinds":["DERIVED_FROM","CONTROLLED_BY"],"direction":"forward"}));
    let data:serde_json::Value=serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data["nodes"].as_array().unwrap().len(),4);
    assert_eq!(data["truncated"],false);
    let bad=call(&mut i,json!({"root":"payload","kinds":[],"direction":"forward"}));
    assert_eq!(bad["result"]["isError"],true);
    let bad=call(&mut i,json!({"root":"payload","kinds":["DERIVED_FROM"],"direction":"forward","edge_budget":5001}));
    assert_eq!(bad["result"]["isError"],true);
}
