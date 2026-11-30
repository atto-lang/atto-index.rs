//! Local-only vector commands. Explicit database, repository identity, commit,
//! and offline model profile. No implicit remote inference or source discovery.
use atto_index::{vector::{graph::{Node,Provenance},EmbeddingProvider,Profile,Scope,VectorStore},vector_git,vector_retrieval::{Identity,LocalHash,MODEL,REVISION},Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::BTreeSet,path::Path};

const TEMPLATE:&str="raw-git-file-commit-v1";
const USAGE:&str="usage: atto-index vector embed DB REPO_ID REPO_DIR COMMIT DIM PATH... | search DB REPO_ID COMMIT DIM QUERY K | related DB REPO_ID COMMIT DIM KIND KEY K | graph DB REPO_ID COMMIT DIM KIND KEY DEPTH LIMIT";
fn number(value:&str,max:usize,zero:bool)->Result<usize>{
    if value.is_empty() || !value.bytes().all(|b|b.is_ascii_digit()) {
        return Err("expected decimal integer".into());
    }
    let n=value.parse::<usize>().map_err(|_|"integer exceeds budget")?;
    if n>max || (!zero&&n==0) { return Err("integer exceeds budget".into()); }
    Ok(n)
}
fn scope<'a>(repository:&'a str,commit:&'a str)->Result<Scope<'a>>{
    if repository.is_empty()||repository.len()>1024||repository.chars().any(char::is_control)
        || !matches!(commit.len(),40|64)||!commit.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) {
        return Err("explicit repository and full lowercase Git commit required".into());
    }
    Ok(Scope{repository,commit})
}
fn profile(dim:&str)->Result<Profile<'static>>{
    Ok(Profile{model:MODEL,revision:REVISION,template:TEMPLATE,dimensions:number(dim,4096,false)?})
}
fn hash(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}
fn scope_json(s:&Scope<'_>,p:&Profile<'_>)->Value{
    json!({"repository":s.repository,"commit":s.commit,"model":p.model,"revision":p.revision,"template":p.template,"dimensions":p.dimensions})
}
fn embed(a:&[String])->Result<Value>{
    if !(7..=134).contains(&a.len()) { return Err(USAGE.into()); }
    let s=scope(&a[2],&a[4])?;
    let p=profile(&a[5])?;
    let repo=Path::new(&a[3]);
    let mut seen=BTreeSet::new();
    for path in &a[6..] {
        atto_index::facts::validate_unit_path(path)?;
        if path.len()>1024||!seen.insert(path) { return Err("invalid or duplicate source path".into()); }
    }
    let commit=vector_git::commit(repo,s.commit)?;
    let mut files=Vec::new();
    let mut total=commit.message.len();
    for path in &a[6..] {
        let f=vector_git::file(repo,s.commit,path)?;
        total+=f.bytes.len();
        if total>32*1024*1024 { return Err("source input exceeds total budget".into()); }
        files.push(f);
    }
    let mut inputs=vec![commit.as_input()];
    inputs.extend(files.iter().map(|f|f.as_input()));
    let mut nodes=vec![Node{identity:Identity{kind:"commit".into(),key:commit.commit.clone()},
        input_sha256:hash(&commit.message),provenance:Provenance::Commit{tree:commit.tree.clone()}}];
    for f in &files{
        nodes.push(Node{identity:Identity{kind:"file".into(),key:f.path.clone()},input_sha256:f.source_sha256.clone(),
            provenance:Provenance::Source{path:f.path.clone(),blob:f.blob.clone(),source_sha256:f.source_sha256.clone()}});
    }
    let mut provider=LocalHash;
    let mut store=VectorStore::open(Path::new(&a[1]))?;
    let receipt=store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&[])?;
    Ok(json!({"scope":scope_json(&s,&p),"entities":receipt.entities,"inferred":receipt.inferred,"reused":receipt.reused,
        "graph_edges":0,"complete_selected_inventory":true,"whole_repository":false,"provider":"offline_lexical_hash"}))
}

pub fn run(a:&[String])->Result<Value>{
    let mode=a.first().map(String::as_str).ok_or(USAGE)?;
    if mode=="embed" {return embed(a);}
    match mode {
        "search" if a.len()==7=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4])?;let k=number(&a[6],100,false)?;
            let mut provider=LocalHash;
            let q=provider.embed(&p,a[5].as_bytes())?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let hits=store.hybrid_search(&s,&p,&a[5],&q,k,None,0,false)?;
            Ok(json!({"scope":scope_json(&s,&p),"ranking":"vector_and_key_fts5","hits":hits.into_iter().map(|h|json!({"kind":h.identity.kind,"key":h.identity.key,"score":h.score,"channels":h.channels})).collect::<Vec<_>>()}))
        }
        "related" if a.len()==8=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4])?;let k=number(&a[7],100,false)?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let hits=store.related(&s,&p,&a[5],&a[6],k)?;
            Ok(json!({"scope":scope_json(&s,&p),"suggested":true,"hits":hits.into_iter().map(|h|json!({"kind":h.kind,"key":h.key,"input_sha256":h.input_sha256,"cosine":h.cosine})).collect::<Vec<_>>()}))
        }
        "graph" if a.len()==9=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4])?;
            let depth=number(&a[7],8,true)?;let limit=number(&a[8],100,false)?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let anchor=Identity{kind:a[5].clone(),key:a[6].clone()};
            let hits=store.graph_walk(&s,&p,&anchor,depth,limit,false)?;
            Ok(json!({"scope":scope_json(&s,&p),"suggested_edges":false,"hits":hits.into_iter().map(|h|json!({"kind":h.identity.kind,"key":h.identity.key,"depth":h.depth,"suggested_path":h.suggested_path})).collect::<Vec<_>>()}))
        }
        _=>Err(USAGE.into()),
    }
}
