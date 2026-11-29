use atto_index::vector_git::{commit, file, declarations_for_file};
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf},process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) { let _=std::fs::remove_dir_all(&self.0); }
}
fn git(root:&Path,args:&[&str])->String {
    let out=Command::new("git").arg("-C").arg(root).args(args).output().unwrap();
    assert!(out.status.success(),"{:?}",args);
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}
#[test]
fn exact_commit_blob_and_source_binding() {
    let root=Scratch(std::env::temp_dir().join(format!("atto-vector-git-{}-{}",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
    std::fs::create_dir(&root.0).unwrap();
    git(&root.0,&["init","-q"]);
    git(&root.0,&["config","user.email","synthetic@example.invalid"]);
    git(&root.0,&["config","user.name","Synthetic"]);
    git(&root.0,&["config","commit.gpgsign","false"]);
    let name="literal [x].atto";
    let original=b"fnc main(): int { return 42; }\n";
    std::fs::write(root.0.join(name),original).unwrap();
    std::fs::write(root.0.join("lfs.atto"),b"version https://git-lfs.github.com/spec/v1\n").unwrap();
    std::fs::write(root.0.join("large.atto"),vec![b'x';1024*1024+1]).unwrap();
    git(&root.0,&["add","--all"]);
    git(&root.0,&["commit","-qm","initial"]);
    let first=git(&root.0,&["rev-parse","HEAD"]);
    std::fs::write(root.0.join(name),b"changed").unwrap();
    git(&root.0,&["add","--",name]);
    git(&root.0,&["commit","-qm","changed"]);
    let second=git(&root.0,&["rev-parse","HEAD"]);
    let pinned=file(&root.0,&first,name).unwrap();
    assert_eq!(pinned.bytes,original);
    assert_eq!(pinned.source_sha256,format!("{:x}",Sha256::digest(original)));
    assert_eq!(file(&root.0,&second,name).unwrap().bytes,b"changed");
    let change=commit(&root.0,&first).unwrap();
    assert_eq!(change.message,b"initial\n");
    assert_eq!(change.tree,git(&root.0,&["rev-parse",&format!("{first}^{{tree}}")]));
    for path in ["missing","../literal [x].atto","lfs.atto","large.atto"] {
        assert!(file(&root.0,&first,path).is_err(),"{path}");
    }
    assert!(file(&root.0,"HEAD",name).is_err());
    assert!(commit(&root.0,"HEAD").is_err());
    let header=serde_json::json!({"kind":"unit","schema":"atto-index-facts-v1","unit":name,
        "source_sha256":pinned.source_sha256,"compiler":"synthetic","compiler_version":"1",
        "outcome":"accepted","diagnostic":null});
    let function=serde_json::json!({"kind":"function","id":"main/0","qname":"main","arity":0,
        "owner":"top","ret":"int","suspends":false,"line":1});
    let facts=format!("{header}\n{function}\n");
    assert_eq!(declarations_for_file(&pinned,&facts).unwrap().len(),1);
    let wrong=facts.replace(name,"other.atto");
    assert!(declarations_for_file(&pinned,&wrong).is_err());
}
