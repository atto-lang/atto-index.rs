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
    let mut u=unit("caller","caller-v1");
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
