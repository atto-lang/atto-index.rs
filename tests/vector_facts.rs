use atto_index::{vector::graph::Relation,vector_facts::project,vector_git::FileInput};
use sha2::{Digest,Sha256};
use std::collections::BTreeSet;
fn digest(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}
fn pinned(path:&str,source:&[u8])->FileInput{
    FileInput{commit:"1".repeat(40),blob:"2".repeat(40),path:path.into(),mode:"100644".into(),source_sha256:digest(source),bytes:source.to_vec()}
}
#[test]
fn compiler_graph_topology_matches_checked_in_pairs(){
    let cases=[
        ("bools",include_bytes!("parity/bools.atto").as_slice(),include_str!("parity/bools.rs.jsonl"),include_str!("parity/bools.java.jsonl"),2,1,0),
        ("chain",include_bytes!("parity/chain.atto").as_slice(),include_str!("parity/chain.rs.jsonl"),include_str!("parity/chain.java.jsonl"),4,3,0),
        ("nested",include_bytes!("parity/nested.atto").as_slice(),include_str!("parity/nested.rs.jsonl"),include_str!("parity/nested.java.jsonl"),2,1,0),
        ("pay",include_bytes!("parity/pay.atto").as_slice(),include_str!("parity/pay.rs.jsonl"),include_str!("parity/pay.java.jsonl"),5,4,1),
        ("reassign",include_bytes!("parity/reassign.atto").as_slice(),include_str!("parity/reassign.rs.jsonl"),include_str!("parity/reassign.java.jsonl"),3,2,1),
    ];
    for (name,source,rust,java,defines,calls,omitted) in cases{
        let unit=atto_index::facts::parse(rust).unwrap();
        let file=pinned(&unit.path,source);
        let a=project(&file,rust).unwrap();
        let b=project(&file,java).unwrap();
        assert_eq!(a.symbols,b.symbols,"{name}");
        assert_eq!(a.nodes,b.nodes,"{name}");
        let topology=|p:&atto_index::vector_facts::Projection|p.edges.iter().map(|e|(e.from.clone(),e.to.clone(),e.relation,e.suggested)).collect::<BTreeSet<_>>();
        assert_eq!(topology(&a),topology(&b),"{name}");
        for (p,raw) in [(&a,rust),(&b,java)]{
            assert_eq!(p.edges.iter().filter(|e|e.relation==Relation::Defines).count(),defines);
            assert_eq!(p.edges.iter().filter(|e|e.relation==Relation::Calls).count(),calls);
            assert_eq!(p.omitted_calls,omitted);
            assert!(p.edges.iter().all(|e|!e.suggested&&e.evidence_sha256==digest(raw.as_bytes())));
        }
        let wrong=pinned("other.atto",source);
        assert!(project(&wrong,rust).is_err());
    }
}
#[test]
fn only_exact_local_nonrecursive_calls_admitted(){
    use serde_json::json;
    let file=pinned("src/test.atto",b"synthetic");
    let header=json!({"kind":"unit","schema":"atto-index-facts-v1","unit":file.path,"source_sha256":file.source_sha256,
        "compiler":"synthetic","compiler_version":"1","outcome":"accepted","diagnostic":null});
    let fun=|name:&str|json!({"kind":"function","id":name,"qname":name,"arity":0,"owner":"top","ret":"int","suspends":false,"line":1});
    let call=|target:&str,kind:&str,certainty:&str|json!({"kind":"call","fn":"a/0","callee":target,"call_kind":kind,"certainty":certainty,"line":1});
    let prefix=format!("{header}\n{}\n{}\n",fun("a/0"),fun("b/0"));
    let cases=[("b/0","call","EXACT",true),("b/0","call","MAY",false),("b/0","call","UNKNOWN",false),
        ("b/0","spawn","EXACT",false),("b/0","send","EXACT",false),("builtin:x","builtin","EXACT",false),
        ("other::b/0","call","EXACT",false),("missing/0","call","EXACT",false),("a/0","call","EXACT",false)];
    for (target,kind,certainty,expected) in cases{
        let raw=format!("{prefix}{}\n",call(target,kind,certainty));
        let p=project(&file,&raw).unwrap();
        assert_eq!(p.edges.iter().filter(|e|e.relation==Relation::Calls).count(),usize::from(expected));
        assert_eq!(p.omitted_calls,usize::from(!expected));
    }
    let raw=format!("{prefix}{}\n{}\n",call("b/0","call","EXACT"),call("b/0","call","EXACT"));
    assert_eq!(project(&file,&raw).unwrap().edges.iter().filter(|e|e.relation==Relation::Calls).count(),1);
    let raw=format!("{prefix}{}\n",call("b/0","invalid","EXACT"));
    assert!(project(&file,&raw).is_err());
}
