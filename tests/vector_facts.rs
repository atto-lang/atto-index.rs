use atto_index::{vector_snapshot::graph::Relation,vector_facts::project,vector_git::FileInput};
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
        assert_eq!(p.edges.iter().filter(|e|e.relation==Relation::Calls).count(),expected as usize);
        assert_eq!(p.omitted_calls,(!expected) as usize);
    }
    let raw=format!("{prefix}{}\n{}\n",call("b/0","call","EXACT"),call("b/0","call","EXACT"));
    assert_eq!(project(&file,&raw).unwrap().edges.iter().filter(|e|e.relation==Relation::Calls).count(),1);
    let raw=format!("{prefix}{}\n",call("b/0","invalid","EXACT"));
    assert!(project(&file,&raw).is_err());
}

#[test]
fn facts_cli_is_pinned_and_separate_from_raw_profile(){
    use serde_json::{json,Value};
    use std::{path::{Path,PathBuf},process::Command};
    struct Scratch(PathBuf);
    impl Drop for Scratch{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn git(p:&Path,args:&[&str])->String{
        let o=Command::new("git").arg("-C").arg(p).args(args).output().unwrap();
        assert!(o.status.success(),"{args:?}: {}",String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().into()
    }
    fn cli(args:&[&str])->std::process::Output{
        Command::new(env!("CARGO_BIN_EXE_atto-index")).args(args).output().unwrap()
    }
    fn successful(args:&[&str])->Value{
        let o=cli(args);assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }
    let root=Scratch(std::env::temp_dir().join(format!("atto-fact-graph-{}-{}",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
    std::fs::create_dir(&root.0).unwrap();
    let repo=root.0.join("repo");std::fs::create_dir(&repo).unwrap();
    git(&repo,&["init","-q"]);git(&repo,&["config","user.name","Test"]);git(&repo,&["config","user.email","test@example.invalid"]);git(&repo,&["config","commit.gpgsign","false"]);
    let source=b"fnc a(): int { return b(); }\nfnc b(): int { return 42; }\n";
    std::fs::write(repo.join("test.atto"),source).unwrap();
    git(&repo,&["add","--all"]);git(&repo,&["commit","-qm","synthetic calls"]);
    let head=git(&repo,&["rev-parse","HEAD"]);
    let header=json!({"kind":"unit","schema":"atto-index-facts-v1","unit":"test.atto","source_sha256":digest(source),
        "compiler":"synthetic","compiler_version":"1","outcome":"accepted","diagnostic":null});
    let fun=|name:&str|json!({"kind":"function","id":format!("{name}/0"),"qname":name,"arity":0,
        "owner":"top","ret":"int","suspends":false,"line":1});
    let call=json!({"kind":"call","fn":"a/0","callee":"b/0","call_kind":"call","certainty":"EXACT","line":1});
    let raw=format!("{header}\n{}\n{}\n{call}\n",fun("a"),fun("b"));
    let facts=root.0.join("test.jsonl");let db=root.0.join("vectors.sqlite");
    let path=db.to_str().unwrap();let repo_path=repo.to_str().unwrap();let facts_path=facts.to_str().unwrap();
    let args=["vector","facts","embed",path,"repo",repo_path,&head,"32","test.atto",facts_path];
    let bad=raw.replace(&digest(source),&"0".repeat(64));
    std::fs::write(&facts,bad).unwrap();
    assert!(!cli(&args).status.success());assert!(!db.exists());
    std::fs::write(&facts,&raw).unwrap();
    let receipt=successful(&args);
    assert_eq!(receipt["entities"],4);assert_eq!(receipt["graph_edges"],3);
    assert_eq!(receipt["producer_authenticated"],false);
    let persisted=successful(&["vector","facts","receipts",path,"repo",&head,"32","10"]);
    assert_eq!(persisted["total"],1);
    assert_eq!(persisted["receipts"][0]["facts_sha256"],digest(raw.as_bytes()));
    let edges=successful(&["vector","facts","edges",path,"repo",&head,"32","10"]);
    assert_eq!(edges["total"],3);assert_eq!(edges["truncated"],false);
    assert!(edges["edges"].as_array().unwrap().iter().all(|e|e["evidence_sha256"]==digest(raw.as_bytes())));
    let walk=successful(&["vector","facts","graph",path,"repo",&head,"32","file","test.atto","2","10"]);
    assert_eq!(walk["hits"].as_array().unwrap().len(),2);
    assert!(!cli(&["vector","search",path,"repo",&head,"32","a","10"]).status.success());
    assert_eq!(successful(&args)["reused"],4);
    // Different producer evidence must not overwrite the immutable graph.
    std::fs::write(&facts,raw.replace("synthetic","alternate")).unwrap();
    assert!(!cli(&args).status.success());
    let after=successful(&["vector","facts","edges",path,"repo",&head,"32","10"]);
    assert_eq!(after,edges);
}

#[test]
fn empty_fact_receipt_is_immutable_and_queryable(){
    use atto_index::{vector_snapshot::{graph::{Node,Provenance},Input,Profile,Scope,VectorStore},vector_retrieval::{Identity,LocalHash,MODEL,REVISION}};
    use std::path::Path;
    let s=Scope{repository:"repo",commit:"1111111111111111111111111111111111111111"};
    let p=Profile{model:MODEL,revision:REVISION,template:atto_index::vector_facts::TEMPLATE,dimensions:32};
    let bytes=b"// empty unit";
    let input=Input{kind:"file",key:"empty.atto",bytes};
    let make=|facts_sha256:String|Node{identity:Identity{kind:"file".into(),key:"empty.atto".into()},
        input_sha256:digest(bytes),provenance:Provenance::SourceFacts{path:"empty.atto".into(),blob:"2".repeat(40),
        source_sha256:digest(bytes),facts_sha256,compiler:"synthetic".into(),compiler_version:"1".into(),compiler_git_sha:None}};
    let node=make(digest(b"facts A"));
    let mut store=VectorStore::open(Path::new(":memory:")).unwrap();
    let mut provider=LocalHash;
    store.publish_inputs_with_graph(&s,&p,std::slice::from_ref(&input),&mut provider,std::slice::from_ref(&node),&[]).unwrap();
    assert_eq!(store.graph_nodes(&s,&p).unwrap(),vec![node.clone()]);
    assert!(store.graph_edges(&s,&p,false).unwrap().is_empty());
    assert!(store.publish_inputs_with_graph(&s,&p,&[input],&mut provider,&[make(digest(b"facts B"))],&[]).is_err());
    assert_eq!(store.graph_nodes(&s,&p).unwrap(),vec![node]);
}
