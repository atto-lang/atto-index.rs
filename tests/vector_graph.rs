use atto_index::{vector::{graph::{Edge,Node,Provenance,Relation},Input,Profile,Scope,VectorStore},vector_retrieval::{Identity,LocalHash,MODEL,REVISION}};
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
