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

#[test]
fn selected_direct_parent_comparison() {
    use atto_index::vector_git::{changes,ChangeKind};
    let root=Scratch(std::env::temp_dir().join(format!("atto-vector-history-{}-{}",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
    std::fs::create_dir(&root.0).unwrap();
    git(&root.0,&["init","-q"]);
    git(&root.0,&["config","user.email","synthetic@example.invalid"]);
    git(&root.0,&["config","user.name","Synthetic"]);
    git(&root.0,&["config","commit.gpgsign","false"]);
    for path in ["same.atto","delete.atto","content [x].atto","mode.atto","both.atto"]{
        std::fs::write(root.0.join(path),b"old\n").unwrap();
    }
    git(&root.0,&["add","--all"]);git(&root.0,&["commit","-qm","initial"]);
    let a=git(&root.0,&["rev-parse","HEAD"]);
    std::fs::remove_file(root.0.join("delete.atto")).unwrap();
    std::fs::write(root.0.join("added.atto"),b"added\n").unwrap();
    std::fs::write(root.0.join("content [x].atto"),b"new\n").unwrap();
    std::fs::write(root.0.join("both.atto"),b"new\n").unwrap();
    git(&root.0,&["add","--all"]);
    git(&root.0,&["update-index","--chmod=+x","mode.atto","both.atto"]);
    git(&root.0,&["commit","-qm","next"]);
    let b=git(&root.0,&["rev-parse","HEAD"]);
    let expected=[("same.atto",ChangeKind::Unchanged),("delete.atto",ChangeKind::Deleted),
        ("content [x].atto",ChangeKind::Content),("mode.atto",ChangeKind::Mode),
        ("both.atto",ChangeKind::ContentAndMode),("added.atto",ChangeKind::Added),("missing.atto",ChangeKind::Absent)];
    let paths:Vec<String>=expected.iter().map(|(p,_)|p.to_string()).collect();
    std::fs::write(root.0.join("same.atto"),b"dirty\n").unwrap();
    let result=changes(&root.0,&a,&b,&paths).unwrap();
    assert_eq!(result.len(),expected.len());
    for (path,kind) in expected {
        assert_eq!(result.iter().find(|row|row.path==path).unwrap().kind,kind);
    }
    assert_eq!(commit(&root.0,&b).unwrap().parents,vec![a.clone()]);
    assert!(changes(&root.0,&b,&a,&paths).is_err());
    assert!(changes(&root.0,"HEAD",&b,&paths).is_err());
    assert!(changes(&root.0,&a,&b,&["same.atto".into(),"same.atto".into()]).is_err());
    assert!(changes(&root.0,&a,&b,&["../same.atto".into()]).is_err());
    git(&root.0,&["add","--all"]);git(&root.0,&["commit","-qm","third"]);
    let c=git(&root.0,&["rev-parse","HEAD"]);
    assert!(changes(&root.0,&a,&c,&paths).is_err());
}
