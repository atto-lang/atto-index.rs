use atto_index::{vector_snapshot::{Entry,Profile,Scope,VectorStore},vector_retrieval::Identity};
use std::{path::{Path,PathBuf},process::Command};
struct Scratch(PathBuf);
impl Drop for Scratch {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn scratch()->Scratch {
    let p=std::env::temp_dir().join(format!("atto-vector-cli-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&p).unwrap();Scratch(p)
}
fn entry(key:&str)->Entry{
    Entry{kind:"file".into(),key:key.into(),input_sha256:"a".repeat(64),vector:vec![1.,0.]}
}
#[test]
fn fts_is_scoped_and_literal(){
    let mut db=VectorStore::open(Path::new(":memory:")).unwrap();
    let a=Scope{repository:"A",commit:"1111111111111111111111111111111111111111"};
    let b=Scope{repository:"B",..a.clone()};
    let p=Profile{model:"test",revision:"r1",template:"v1",dimensions:2};
    db.publish(&a,&p,&[entry("actor_heap.atto"),entry("mailbox.atto"),entry("日本語.atto")]).unwrap();
    let expected=db.lexical_search(&a,&p,"actor",100).unwrap();
    assert_eq!(expected,vec![Identity{kind:"file".into(),key:"actor_heap.atto".into()}]);
    db.publish(&b,&p,&[entry("actor_heap_other.atto"),entry("actor_other.atto")]).unwrap();
    assert_eq!(expected,db.lexical_search(&a,&p,"actor",100).unwrap());
    assert_eq!(db.lexical_search(&a,&p,"日本語",1).unwrap().len(),1);
    assert_eq!(db.lexical_search(&a,&p,"\"actor\" OR mailbox*",100).unwrap().len(),2);
    assert!(db.lexical_search(&a,&p,"---",1).is_err());
    assert_eq!(db.hybrid_search(&a,&p,"actor",&[1.,0.],1,None,0,false).unwrap()[0].identity,expected[0]);
}
fn git(p:&Path,args:&[&str])->String{
    let x=Command::new("git").arg("-C").arg(p).args(args).output().unwrap();
    assert!(x.status.success(),"{args:?}");
    String::from_utf8(x.stdout).unwrap().trim().to_owned()
}
fn cli(args:&[&str])->std::process::Output{
    Command::new(env!("CARGO_BIN_EXE_atto-index")).args(args).output().unwrap()
}
#[test]
fn local_cli_pins_content_and_reads_without_creating_database(){
    let s=scratch();let repo=s.0.join("repo");std::fs::create_dir(&repo).unwrap();
    git(&repo,&["init","-q"]);git(&repo,&["config","user.email","test@example.invalid"]);git(&repo,&["config","user.name","Test"]);git(&repo,&["config","commit.gpgsign","false"]);
    std::fs::write(repo.join("actor.atto"),b"actor heap ownership").unwrap();
    git(&repo,&["add","--all"]);git(&repo,&["commit","-qm","initial ownership"]);
    let head=git(&repo,&["rev-parse","HEAD"]);let db=s.0.join("vectors.sqlite");let path=db.to_str().unwrap();
    assert!(!cli(&["vector","search",path,"repo",&head,"32","actor","5"]).status.success());
    assert!(!db.exists());
    let out=cli(&["vector","embed",path,"repo",repo.to_str().unwrap(),&head,"32","actor.atto"]);
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    let receipt:serde_json::Value=serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["entities"],2);
    std::fs::write(repo.join("actor.atto"),b"uncommitted unrelated text").unwrap();
    let out=cli(&["vector","embed",path,"repo",repo.to_str().unwrap(),&head,"32","actor.atto"]);
    assert!(out.status.success());
    let receipt:serde_json::Value=serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["reused"],2);
    let before=std::fs::read(&db).unwrap();
    let out=cli(&["vector","search",path,"repo",&head,"32","actor","5"]);
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    let hits:serde_json::Value=serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(hits["hits"][0]["key"],"actor.atto");
    assert_eq!(before,std::fs::read(&db).unwrap());
    assert!(!cli(&["vector","search",path,"other",&head,"32","actor","5"]).status.success());
}
