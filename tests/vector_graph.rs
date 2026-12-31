use atto_index::{vector_snapshot::{graph::{Edge,Node,Provenance,Relation},Input,Profile,Scope,VectorStore},vector_retrieval::{Identity,LocalHash,MODEL,REVISION}};
use sha2::{Digest,Sha256};
use std::path::Path;
fn hash(bytes:&[u8])->String { format!("{:x}",Sha256::digest(bytes)) }
fn id(kind:&str,key:&str)->Identity { Identity{kind:kind.into(),key:key.into()} }
fn node(key:&str,bytes:&[u8])->Node { Node{identity:id("concept",key),input_sha256:hash(bytes),provenance:Provenance::Record{evidence_sha256:hash(key.as_bytes())}} }
fn edge(a:&str,b:&str,suggested:bool)->Edge { Edge{from:id("concept",a),to:id("concept",b),relation:if suggested {Relation::SimilarTo}else{Relation::DependsOn},suggested,evidence_sha256:hash(b"evidence")} }
#[test]
fn atomic_graph_publication_and_directed_walk() {
    let mut store=VectorStore::open(Path::new(":memory:")).unwrap();
    let s=Scope{repository:"synthetic",commit:"1111111111111111111111111111111111111111"};
    let p=Profile{model:MODEL,revision:REVISION,template:"test-v1",dimensions:32};
    let inputs=[Input{kind:"concept",key:"a",bytes:b"actor"},Input{kind:"concept",key:"b",bytes:b"heap"},Input{kind:"concept",key:"c",bytes:b"mailbox"}];
    let mut nodes=vec![node("a",b"actor"),node("b",b"heap"),node("c",b"mailbox")];
    let mut edges=vec![edge("a","b",false),edge("b","a",false),edge("b","c",true)];
    let mut provider=LocalHash;
    nodes[0].input_sha256=hash(b"wrong");
    assert!(store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&edges).is_err());
    assert!(store.search(&s,&p,&[1.;32],1).is_err());
    nodes[0]=node("a",b"actor");
    assert_eq!(store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&edges).unwrap().inferred,3);
    let visits=store.graph_walk(&s,&p,&id("concept","a"),8,3,false).unwrap();
    assert_eq!(visits.len(),1);
    assert_eq!(visits[0].identity,id("concept","b"));
    assert!(!visits[0].suggested_path);
    let visits=store.graph_walk(&s,&p,&id("concept","a"),8,3,true).unwrap();
    assert_eq!(visits.len(),2);
    assert_eq!(visits[1].identity,id("concept","c"));
    assert_eq!(visits[1].depth,2);
    assert!(visits[1].suggested_path);
    assert!(store.graph_walk(&s,&p,&id("concept","a"),8,1,true).is_err());
    assert_eq!(store.graph_edges(&s,&p,false).unwrap().len(),2);
    let query=vec![1.;32];
    let hybrid=store.hybrid_graph_search(&s,&p,&query,&id("concept","a"),8,2,false).unwrap();
    assert_eq!(hybrid[0].identity,id("concept","b"));
    assert_eq!(hybrid[0].channels,2);
    assert!(hybrid.iter().all(|h|h.identity!=id("concept","a")));
    assert_eq!(store.hybrid_graph_search(&s,&p,&query,&id("concept","a"),8,2,true).unwrap().len(),2);
    assert_eq!(store.graph_nodes(&s,&p).unwrap().len(),3);
    nodes.reverse(); edges.reverse();
    assert_eq!(store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&edges).unwrap().inferred,0);
    edges.pop();
    assert!(store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&edges).is_err());
    assert_eq!(store.graph_edges(&s,&p,true).unwrap().len(),3);
    let other=Scope{repository:"other",..s.clone()};
    assert!(store.graph_walk(&other,&p,&id("concept","a"),8,3,true).is_err());
    let next=Scope{commit:"2222222222222222222222222222222222222222",..s.clone()};
    let mut invalid=edge("a","c",false); invalid.relation=Relation::SimilarTo;
    assert!(store.publish_inputs_with_graph(&next,&p,&inputs,&mut provider,&nodes,&[invalid]).is_err());
    assert!(store.search(&next,&p,&[1.;32],1).is_err());
}

#[test]
fn history_receipts_bind_exact_edges_and_parent_profile(){
    use atto_index::{vector_snapshot::graph::history_change_digest,vector_git::TreeEntry};
    let s=Scope{repository:"repo",commit:"1111111111111111111111111111111111111111"};
    let parent="2222222222222222222222222222222222222222";
    let template=format!("raw-git-history-v1:{parent}");
    let p=Profile{model:MODEL,revision:REVISION,template:&template,dimensions:32};
    let c=Node{identity:id("commit",s.commit),input_sha256:hash(b"commit message"),
        provenance:Provenance::CommitHistory{tree:"3".repeat(40),parent:parent.into(),parent_tree:"4".repeat(40)}};
    let file=Node{identity:id("file","a.atto"),input_sha256:hash(b"source"),
        provenance:Provenance::HistorySource{path:"a.atto".into(),blob:"5".repeat(40),source_sha256:hash(b"source"),
            mode:"100644".into(),before:Some(TreeEntry{blob:"6".repeat(40),mode:"100644".into()})}};
    let e=Edge{from:c.identity.clone(),to:file.identity.clone(),relation:Relation::Changes,suggested:false,
        evidence_sha256:history_change_digest(&s,&c,&file).unwrap().unwrap()};
    let nodes=[c.clone(),file.clone()];
    let inputs=[Input{kind:"commit",key:s.commit,bytes:b"commit message"},Input{kind:"file",key:"a.atto",bytes:b"source"}];
    let mut db=VectorStore::open(Path::new(":memory:")).unwrap();let mut provider=LocalHash;
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[]).is_err());
    let mut bad=e.clone();bad.evidence_sha256=hash(b"wrong");
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[bad]).is_err());
    let mut unsupported=e.clone();unsupported.relation=Relation::Proves;
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[e.clone(),unsupported]).is_err());
    let wrong=Profile{template:"raw-git-history-v1:0000000000000000000000000000000000000000",..p.clone()};
    assert!(db.publish_inputs_with_graph(&s,&wrong,&inputs,&mut provider,&nodes,std::slice::from_ref(&e)).is_err());
    db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,std::slice::from_ref(&e)).unwrap();
    assert_eq!(db.graph_edges(&s,&p,false).unwrap(),vec![e.clone()]);
    assert_eq!(db.graph_walk(&s,&p,&c.identity,1,2,false).unwrap()[0].identity,file.identity);
    let mut changed=file.clone();
    if let Provenance::HistorySource{before,..}=&mut changed.provenance{*before=None;}
    assert_ne!(history_change_digest(&s,&c,&changed).unwrap(),Some(e.evidence_sha256.clone()));
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&[c,changed],&[e]).is_err());
}

#[test]
fn fact_graph_rejects_disagreeing_symbol_and_edge_receipts(){
    let s=Scope{repository:"repo",commit:"1111111111111111111111111111111111111111"};
    let p=Profile{model:MODEL,revision:REVISION,template:atto_index::vector_facts::TEMPLATE,dimensions:32};
    let key=r#"["a.atto","f/0"]"#;
    let f=Node{identity:id("file","a.atto"),input_sha256:hash(b"source"),provenance:Provenance::SourceFacts{
        path:"a.atto".into(),blob:"2".repeat(40),source_sha256:hash(b"source"),facts_sha256:hash(b"facts"),
        compiler:"synthetic".into(),compiler_version:"1".into(),compiler_git_sha:None}};
    let symbol=Node{identity:id("symbol",key),input_sha256:hash(b"function"),provenance:Provenance::Source{
        path:"a.atto".into(),blob:"2".repeat(40),source_sha256:hash(b"source")}};
    let edge=Edge{from:f.identity.clone(),to:symbol.identity.clone(),relation:Relation::Defines,suggested:false,evidence_sha256:hash(b"facts")};
    let inputs=[Input{kind:"file",key:"a.atto",bytes:b"source"},Input{kind:"symbol",key,bytes:b"function"}];
    let mut db=VectorStore::open(Path::new(":memory:")).unwrap();let mut provider=LocalHash;
    let mut bad_symbol=symbol.clone();
    if let Provenance::Source{blob,..}=&mut bad_symbol.provenance{*blob="3".repeat(40);}
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&[f.clone(),bad_symbol],std::slice::from_ref(&edge)).is_err());
    let mut bad_edge=edge.clone();bad_edge.evidence_sha256=hash(b"other facts");
    let nodes=[f,symbol];
    let mut unsupported=edge.clone();unsupported.relation=Relation::Calls;
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[edge.clone(),unsupported]).is_err());
    let mut unsupported=edge.clone();unsupported.relation=Relation::Proves;
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[edge.clone(),unsupported]).is_err());
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[]).is_err());
    assert!(db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[bad_edge]).is_err());
    db.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,std::slice::from_ref(&edge)).unwrap();
    assert_eq!(db.graph_edges(&s,&p,false).unwrap(),vec![edge]);
}

#[test]
fn reserved_profiles_require_graph_and_reject_missing_receipts_on_reads(){
    use atto_index::vector_snapshot::Entry;
    let s=Scope{repository:"repo",commit:"1111111111111111111111111111111111111111"};
    let p=Profile{model:MODEL,revision:REVISION,template:atto_index::vector_facts::TEMPLATE,dimensions:32};
    let bytes=b"empty source";
    let input=Input{kind:"file",key:"a.atto",bytes};
    let mut db=VectorStore::open(Path::new(":memory:")).unwrap();
    let mut provider=LocalHash;
    let entry=Entry{kind:"file".into(),key:"a.atto".into(),input_sha256:hash(bytes),vector:vec![1.;32]};
    assert!(db.publish(&s,&p,std::slice::from_ref(&entry)).is_err());
    assert!(db.publish_inputs(&s,&p,std::slice::from_ref(&input),&mut provider).is_err());
    assert!(db.search(&s,&p,&[1.;32],1).is_err());
    // Simulate an earlier version's incomplete publication through direct SQL.
    let root=std::env::temp_dir().join(format!("atto-vector-receipt-{}-{}.sqlite",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
    let scratch=Scratch(root);
    let mut persisted=VectorStore::open(&scratch.0).unwrap();
    let node=Node{identity:id("file","a.atto"),input_sha256:hash(bytes),provenance:Provenance::SourceFacts{
        path:"a.atto".into(),blob:"2".repeat(40),source_sha256:hash(bytes),facts_sha256:hash(b"facts"),
        compiler:"synthetic".into(),compiler_version:"1".into(),compiler_git_sha:None}};
    persisted.publish_inputs_with_graph(&s,&p,&[input],&mut provider,&[node],&[]).unwrap();
    assert_eq!(persisted.search(&s,&p,&[1.;32],1).unwrap().len(),1);
    let sql=rusqlite::Connection::open(&scratch.0).unwrap();
    sql.execute("DELETE FROM vector_graph_v1",[]).unwrap();
    assert!(persisted.search(&s,&p,&[1.;32],1).is_err());
    assert!(persisted.related(&s,&p,"file","a.atto",1).is_err());
    assert!(persisted.lexical_search(&s,&p,"a",1).is_err());
    assert!(persisted.hybrid_search(&s,&p,"a",&[1.;32],1,None,0,false).is_err());
}
