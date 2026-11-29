use atto_index::*;
use rusqlite::Connection;
use std::{path::{Path,PathBuf},sync::atomic::{AtomicU64,Ordering}};
static NEXT:AtomicU64=AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {fn new()->Self{let p=std::env::temp_dir().join(format!("atto-index-oracle-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&p).unwrap();Self(p)}}
impl Drop for Temp {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn unit(id:&str, version:u8, target:Option<(&str,u8)>)->Unit {
    Unit{id:id.into(),fingerprint:format!("{id}:{version}"),nodes:vec![Node{id:id.into(),kind:"fnc".into(),name:format!("{id}-{version}"),evidence:format!("{id}:span")}],
    dependencies:target.iter().map(|(t,v)|Dependency{target:(*t).into(),fingerprint:format!("{t}:{v}")}).collect(),
    edges:target.iter().map(|(t,_)|Edge{source:id.into(),target:(*t).into(),kind:"CALLS".into(),certainty:"MAY".into(),evidence:"checked-call-site".into()}).collect()}
}
fn delta(base:i64,units:Vec<Unit>,deleted:Vec<String>)->Delta{Delta{schema:1,config:"oracle".into(),base_generation:base,units,deleted}}
fn normalized(p:&Path)->Vec<Vec<Vec<String>>> {
    let c=Connection::open(p).unwrap();
    ["SELECT id,fingerprint FROM units ORDER BY id",
    "SELECT owner,target,fingerprint FROM dependencies ORDER BY owner,target",
    "SELECT id,owner,kind,name,evidence FROM nodes ORDER BY id",
    "SELECT owner,source,target,kind,certainty,evidence FROM edges ORDER BY owner,source,target,kind,certainty,evidence"].iter().map(|sql|{
        let mut q=c.prepare(sql).unwrap();let n=q.column_count();
        let rows=q.query_map([],|r|(0..n).map(|i|r.get::<_,String>(i)).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
        rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
    }).collect()
}
#[test] fn clean_rebuild_equivalence_for_all_small_edits(){
    // Exhaustive finite edit domain: two independent version bits and
    // optional callee deletion; compare every intermediate to a fresh DB.
    let t=Temp::new();let p=t.0.join("inc.db");let mut i=Index::initialize(&p,"oracle").unwrap();
    let mut old=(0u8,0u8,true);
    i.apply(&delta(0,vec![unit("a",4,Some(("b",0))),unit("b",0,None),unit("untouched",0,None)],vec![])).unwrap();
    let guard=Connection::open(&p).unwrap();
    guard.execute_batch("CREATE TRIGGER untouched BEFORE DELETE ON units WHEN OLD.id='untouched' BEGIN SELECT RAISE(ABORT,'unexpected rewrite'); END;").unwrap();
    let mut generation=1;
    for mask in 0..8u8 {
        let new=(mask&1,(mask>>1)&1,mask&4==0);
        let mut updates=vec![];let mut deletes=vec![];
        if new.2 && (!old.2 || new.1!=old.1){updates.push(unit("b",new.1,None));}
        if old.2 && !new.2{deletes.push("b".into());}
        if new.0!=old.0 || new.2!=old.2 || (new.2 && new.1!=old.1) {
            // Fingerprint covers emitted facts, including call-target version.
            updates.push(unit("a",new.0+if new.2{4+2*new.1}else{0},if new.2{Some(("b",new.1))}else{None}));
        }
        generation=i.apply(&delta(generation,updates,deletes)).unwrap();
        let clean=t.0.join(format!("clean-{mask}.db"));let mut c=Index::initialize(&clean,"oracle").unwrap();
        let a_version=new.0+if new.2{4+2*new.1}else{0};
        let mut all=vec![unit("a",a_version,if new.2{Some(("b",new.1))}else{None}),unit("untouched",0,None)];
        if new.2{all.push(unit("b",new.1,None));}
        c.apply(&delta(0,all,vec![])).unwrap();
        assert_eq!(normalized(&p),normalized(&clean),"edit {mask}");
        old=new;
    }
}
#[test] fn cross_unit_dependency_omission_rolls_back(){
    let t=Temp::new();let p=t.0.join("db");let mut i=Index::initialize(&p,"oracle").unwrap();
    let mut a=unit("a",0,Some(("b",0)));a.dependencies.clear();
    assert!(i.apply(&delta(0,vec![a,unit("b",0,None)],vec![])).is_err());
    assert_eq!(i.status().unwrap().generation,0);
    i.apply(&delta(0,vec![unit("a",0,Some(("b",0))),unit("b",0,None)],vec![])).unwrap();
    assert!(i.apply(&delta(1,vec![unit("b",1,None)],vec![])).is_err());
    assert_eq!(i.status().unwrap().generation,1);
}
#[test] fn interrupted_sqlite_writer_leaves_prior_facts(){
    let t=Temp::new();let p=t.0.join("db");let mut i=Index::initialize(&p,"oracle").unwrap();
    i.apply(&delta(0,vec![unit("a",0,None)],vec![])).unwrap();
    let before=normalized(&p);
    {let mut c=Connection::open(&p).unwrap();let tx=c.transaction().unwrap();tx.execute("UPDATE units SET fingerprint='uncommitted'",[]).unwrap();tx.execute("UPDATE meta SET generation=2",[]).unwrap();}
    assert_eq!(normalized(&p),before);assert_eq!(Index::open(&p,false).unwrap().status().unwrap().generation,1);
}

#[test] fn bounded_cross_unit_dependency_model(){
    // All 27 owner/source/target assignments × 8 dependency sets.
    // This exercises the Rust transaction (not merely a standalone SQL rule).
    let t=Temp::new();
    let ids=["a","b","c"];
    for owner in 0..3 {for src in 0..3 {for dst in 0..3 {for mask in 0..8u8 {
        let path=t.0.join(format!("model-{owner}-{src}-{dst}-{mask}.db"));
        let mut i=Index::initialize(&path,"oracle").unwrap();
        let mut units:Vec<_>=ids.iter().map(|id|unit(id,0,None)).collect();
        units[src].nodes.push(Node{id:"source".into(),kind:"value".into(),name:"s".into(),evidence:"fixture".into()});
        units[dst].nodes.push(Node{id:"target".into(),kind:"value".into(),name:"t".into(),evidence:"fixture".into()});
        for j in 0..3 {if mask&(1<<j)!=0 {
            units[owner].dependencies.push(Dependency{target:ids[j].into(),fingerprint:format!("{}:0",ids[j])});
        }}
        units[owner].edges.push(Edge{source:"source".into(),target:"target".into(),kind:"DERIVED_FROM".into(),certainty:"MAY".into(),evidence:"fixture".into()});
        let expected=[src,dst].iter().all(|&j|j==owner || mask&(1<<j)!=0);
        assert_eq!(i.apply(&delta(0,units,vec![])).is_ok(),expected,"{owner}/{src}/{dst}/{mask}");
        assert_eq!(i.status().unwrap().generation,i64::from(expected));
    }}}}
}

#[test] fn repeated_identical_facts_do_not_write_and_reused_fingerprint_is_rejected(){
    let t=Temp::new();let p=t.0.join("db");let mut i=Index::initialize(&p,"oracle").unwrap();
    let mut a=unit("a",0,None);
    a.nodes.push(Node{id:"second".into(),kind:"value".into(),name:"v".into(),evidence:"p".into()});
    i.apply(&delta(0,vec![a],vec![])).unwrap();
    let guard=Connection::open(&p).unwrap();
    guard.execute_batch("CREATE TRIGGER no_rewrite BEFORE DELETE ON units WHEN OLD.id='a' BEGIN SELECT RAISE(ABORT,'rewritten'); END;").unwrap();
    let mut same=unit("a",0,None);
    same.nodes.insert(0,Node{id:"second".into(),kind:"value".into(),name:"v".into(),evidence:"p".into()});
    assert_eq!(i.apply(&delta(1,vec![same],vec![])).unwrap(),1);
    let mut wrong=unit("a",0,None);
    wrong.nodes.push(Node{id:"second".into(),kind:"value".into(),name:"other".into(),evidence:"p".into()});
    assert!(i.apply(&delta(1,vec![wrong,unit("b",0,None)],vec![])).unwrap_err().to_string().contains("fingerprint reused"));
    assert_eq!(i.status().unwrap().generation,1);
    assert!(i.find("b-0",10).unwrap().is_empty());
}
