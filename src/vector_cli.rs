//! Local-only vector commands. Explicit database, repository identity, commit,
//! and offline model profile. No implicit remote inference or source discovery.
use atto_index::{vector_snapshot::{graph::{Node,Provenance,Edge,Relation,history_change_digest},EmbeddingProvider,Profile,Scope,VectorStore},vector_git,vector_facts,vector_retrieval::{Identity,LocalHash,MODEL,REVISION},Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::BTreeSet,io::Read,path::Path};

const TEMPLATE:&str="raw-git-file-commit-v1";
const USAGE:&str="usage: atto-index vector embed DB REPO_ID REPO_DIR COMMIT DIM PATH... | search DB REPO_ID COMMIT DIM QUERY K | related DB REPO_ID COMMIT DIM KIND KEY K | graph DB REPO_ID COMMIT DIM KIND KEY DEPTH LIMIT | edges DB REPO_ID COMMIT DIM K; use vector facts for the compiler-facts profile";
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
fn profile<'a>(dim:&str,template:&'a str)->Result<Profile<'a>>{
    Ok(Profile{model:MODEL,revision:REVISION,template,dimensions:number(dim,4096,false)?})
}
fn hash(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}
fn scope_json(s:&Scope<'_>,p:&Profile<'_>)->Value{
    json!({"repository":s.repository,"commit":s.commit,"model":p.model,"revision":p.revision,"template":p.template,"dimensions":p.dimensions})
}
fn embed(a:&[String])->Result<Value>{
    if !(7..=134).contains(&a.len()) { return Err(USAGE.into()); }
    let s=scope(&a[2],&a[4])?;
    let p=profile(&a[5],TEMPLATE)?;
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

fn read_facts(path:&str,max:usize)->Result<String>{
    let f=std::fs::File::open(path).map_err(|e|e.to_string())?;
    if !f.metadata().map_err(|e|e.to_string())?.is_file(){return Err("facts must be a regular file".into());}
    let mut bytes=Vec::new();
    f.take((max+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>max{return Err("facts input exceeds total budget".into());}
    String::from_utf8(bytes).map_err(|e|e.to_string())
}

fn embed_facts(a:&[String])->Result<Value>{
    if !(8..=262).contains(&a.len())||(a.len()-6)%2!=0{return Err("usage: atto-index vector facts embed DB REPO_ID REPO_DIR COMMIT DIM PATH FACTS.jsonl [PATH FACTS.jsonl ...]".into());}
    let s=scope(&a[2],&a[4])?;
    let p=profile(&a[5],vector_facts::TEMPLATE)?;
    let repo=Path::new(&a[3]);
    let mut seen=BTreeSet::new();
    for pair in a[6..].chunks_exact(2){
        atto_index::facts::validate_unit_path(&pair[0])?;
        if pair[0].len()>1024||!seen.insert(pair[0].clone()){return Err("invalid or duplicate source path".into());}
    }
    let commit=vector_git::commit(repo,s.commit)?;
    let mut files=Vec::new();
    let mut projections=Vec::new();
    let mut nodes=vec![Node{identity:Identity{kind:"commit".into(),key:commit.commit.clone()},input_sha256:hash(&commit.message),provenance:Provenance::Commit{tree:commit.tree.clone()}}];
    let mut edges=Vec::new();
    let mut receipts=Vec::new();
    let mut total=commit.message.len();
    let mut facts_remaining=64*1024*1024;
    let mut omitted=0usize;
    for pair in a[6..].chunks_exact(2){
        let file=vector_git::file(repo,s.commit,&pair[0])?;
        let raw=read_facts(&pair[1],facts_remaining)?;
        facts_remaining-=raw.len();
        let projection=vector_facts::project(&file,&raw)?;
        total+=file.bytes.len();
        for symbol in &projection.symbols{total+=symbol.bytes.len();}
        if total>32*1024*1024||nodes.len()+1+projection.nodes.len()>10_000||edges.len()+projection.edges.len()>20_000{
            return Err("fact graph inventory exceeds total budget".into());
        }
        receipts.push(json!({"unit":file.path,"blob":file.blob,"source_sha256":file.source_sha256,"facts_sha256":projection.facts_sha256,
            "compiler":projection.compiler,"compiler_version":projection.compiler_version,"compiler_git_sha":projection.compiler_git_sha,
            "omitted_calls":projection.omitted_calls}));
        omitted+=projection.omitted_calls;
        nodes.push(Node{identity:Identity{kind:"file".into(),key:file.path.clone()},input_sha256:file.source_sha256.clone(),
            provenance:Provenance::SourceFacts{path:file.path.clone(),blob:file.blob.clone(),source_sha256:file.source_sha256.clone(),
                facts_sha256:projection.facts_sha256.clone(),compiler:projection.compiler.clone(),
                compiler_version:projection.compiler_version.clone(),compiler_git_sha:projection.compiler_git_sha.clone()}});
        nodes.extend(projection.nodes.iter().cloned());
        edges.extend(projection.edges.iter().cloned());
        files.push(file);projections.push(projection);
    }
    let mut inputs=vec![commit.as_input()];
    inputs.extend(files.iter().map(|f|f.as_input()));
    for projection in &projections{inputs.extend(projection.symbols.iter().map(|sym|sym.as_input()));}
    let mut provider=LocalHash;
    let mut store=VectorStore::open(Path::new(&a[1]))?;
    let receipt=store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&edges)?;
    Ok(json!({"scope":scope_json(&s,&p),"entities":receipt.entities,"inferred":receipt.inferred,"reused":receipt.reused,
        "graph_edges":edges.len(),"omitted_calls":omitted,"facts_receipts":receipts,"whole_repository":false,"producer_authenticated":false}))
}

fn history_embed(a:&[String],parent:&str,template:&str)->Result<Value>{
    if !(7..=134).contains(&a.len()){return Err("usage: atto-index vector history PARENT embed DB REPO_ID REPO_DIR CHILD DIM PATH...".into());}
    let s=scope(&a[2],&a[4])?;let p=profile(&a[5],template)?;
    let repo=Path::new(&a[3]);
    let changes=vector_git::changes(repo,parent,s.commit,&a[6..])?;
    let old=vector_git::commit(repo,parent)?;
    let commit=vector_git::commit(repo,s.commit)?;
    let mut total=commit.message.len();
    let cn=Node{identity:Identity{kind:"commit".into(),key:commit.commit.clone()},input_sha256:hash(&commit.message),
        provenance:Provenance::CommitHistory{tree:commit.tree.clone(),parent:old.commit,parent_tree:old.tree}};
    let mut nodes=vec![cn.clone()];let mut edges=Vec::new();let mut files=Vec::new();
    for change in changes{
        let current=change.after.ok_or("history embed requires live child files; use vector changes for absent or deleted paths")?;
        let file=vector_git::file(repo,s.commit,&change.path)?;
        if file.blob!=current.blob||file.mode!=current.mode{return Err("history file does not match tree comparison".into());}
        total+=file.bytes.len();
        if total>32*1024*1024{return Err("source input exceeds total budget".into());}
        let n=Node{identity:Identity{kind:"file".into(),key:file.path.clone()},input_sha256:file.source_sha256.clone(),
            provenance:Provenance::HistorySource{path:file.path.clone(),blob:file.blob.clone(),source_sha256:file.source_sha256.clone(),
                mode:file.mode.clone(),before:change.before}};
        if let Some(d)=history_change_digest(&s,&cn,&n)?{
            edges.push(Edge{from:cn.identity.clone(),to:n.identity.clone(),relation:Relation::Changes,suggested:false,evidence_sha256:d});
        }
        nodes.push(n);files.push(file);
    }
    let mut inputs=vec![commit.as_input()];inputs.extend(files.iter().map(|f|f.as_input()));
    let mut provider=LocalHash;
    let mut store=VectorStore::open(Path::new(&a[1]))?;
    let receipt=store.publish_inputs_with_graph(&s,&p,&inputs,&mut provider,&nodes,&edges)?;
    Ok(json!({"scope":scope_json(&s,&p),"parent":parent,"entities":receipt.entities,"inferred":receipt.inferred,"reused":receipt.reused,
        "graph_edges":edges.len(),"whole_repository":false,"child_blobs_rehashed":true,"parent_blob_contents_verified":false}))
}

pub fn run(a:&[String])->Result<Value>{
    if a.first().map(String::as_str)==Some("declaration-changes"){
        if a.len()!=7{return Err("usage: atto-index vector declaration-changes REPO_DIR PARENT CHILD PATH BEFORE_FACTS AFTER_FACTS".into());}
        let before=read_facts(&a[5],32*1024*1024)?;
        let after=read_facts(&a[6],32*1024*1024)?;
        let result=vector_git::declaration_changes(Path::new(&a[1]),&a[2],&a[3],&a[4],&before,&after)?;
        return Ok(json!({"parent":a[2],"child":a[3],"path":a[4],"direct_parent":true,
            "before_source_sha256":result.before_source_sha256,"after_source_sha256":result.after_source_sha256,
            "before_facts_sha256":result.before_facts_sha256,"after_facts_sha256":result.after_facts_sha256,
            "compiler":result.compiler,"compiler_version":result.compiler_version,"compiler_git_sha":result.compiler_git_sha,
            "producer_authenticated":false,"function_bodies_compared":false,"whole_repository":false,
            "declarations":result.declarations.into_iter().map(|x|json!({"kind":x.kind(),"key":x.key,
                "before_sha256":x.before_sha256,"after_sha256":x.after_sha256})).collect::<Vec<_>>()}));
    }
    if a.first().map(String::as_str)==Some("history"){
        let parent=a.get(1).ok_or("missing history parent")?;
        if !matches!(parent.len(),40|64)||!parent.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)){
            return Err("full lowercase parent Git OID required".into());
        }
        let template=format!("raw-git-history-v1:{parent}");
        let rest=&a[2..];
        return if rest.first().map(String::as_str)==Some("embed"){history_embed(rest,parent,&template)}else{run_mode(rest,&template)};
    }
    if a.first().map(String::as_str)==Some("changes"){
        if !(5..=132).contains(&a.len()){return Err("usage: atto-index vector changes REPO_DIR PARENT CHILD PATH...".into());}
        let result=vector_git::changes(Path::new(&a[1]),&a[2],&a[3],&a[4..])?;
        let entry=|e:Option<vector_git::TreeEntry>|e.map(|x|json!({"blob":x.blob,"mode":x.mode}));
        return Ok(json!({"parent":a[2],"child":a[3],"direct_parent":true,"whole_repository":false,
            "blob_content_verified":false,"changes":result.into_iter().map(|x|json!({"path":x.path,"kind":x.kind.name(),
                "before":entry(x.before),"after":entry(x.after)})).collect::<Vec<_>>()}));
    }
    if a.first().map(String::as_str)==Some("facts"){return run_mode(&a[1..],vector_facts::TEMPLATE);}
    run_mode(a,TEMPLATE)
}

fn run_mode(a:&[String],template:&str)->Result<Value>{
    let mode=a.first().map(String::as_str).ok_or(USAGE)?;
    if mode=="embed" {return if template==vector_facts::TEMPLATE{embed_facts(a)}else{embed(a)};}
    match mode {
        "search" if a.len()==7=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4],template)?;let k=number(&a[6],100,false)?;
            let mut provider=LocalHash;
            let q=provider.embed(&p,a[5].as_bytes())?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let hits=store.hybrid_search(&s,&p,&a[5],&q,k,None,0,false)?;
            Ok(json!({"scope":scope_json(&s,&p),"ranking":"vector_and_key_fts5","hits":hits.into_iter().map(|h|json!({"kind":h.identity.kind,"key":h.identity.key,"score":h.score,"channels":h.channels})).collect::<Vec<_>>()}))
        }
        "related" if a.len()==8=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4],template)?;let k=number(&a[7],100,false)?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let hits=store.related(&s,&p,&a[5],&a[6],k)?;
            Ok(json!({"scope":scope_json(&s,&p),"suggested":true,"hits":hits.into_iter().map(|h|json!({"kind":h.kind,"key":h.key,"input_sha256":h.input_sha256,"cosine":h.cosine})).collect::<Vec<_>>()}))
        }
        "receipts" if a.len()==6=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4],template)?;let k=number(&a[5],100,false)?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let receipts:Vec<_>=store.graph_nodes(&s,&p)?.into_iter().filter_map(|n|match n.provenance {
                Provenance::SourceFacts{path,blob,source_sha256,facts_sha256,compiler,compiler_version,compiler_git_sha}=>{
                    Some(json!({"unit":path,"blob":blob,"source_sha256":source_sha256,"facts_sha256":facts_sha256,
                        "compiler":compiler,"compiler_version":compiler_version,"compiler_git_sha":compiler_git_sha}))
                },
                Provenance::CommitHistory{tree,parent,parent_tree}=>Some(json!({"kind":"commit_history","tree":tree,"parent":parent,"parent_tree":parent_tree})),
                Provenance::HistorySource{path,blob,source_sha256,mode,before}=>Some(json!({"kind":"history_source","unit":path,"blob":blob,
                    "source_sha256":source_sha256,"mode":mode,"before":before.map(|e|json!({"blob":e.blob,"mode":e.mode}))})),
                _=>None,
            }).collect();
            let total=receipts.len();
            Ok(json!({"scope":scope_json(&s,&p),"total":total,"truncated":total>k,"producer_authenticated":false,
                "receipts":receipts.into_iter().take(k).collect::<Vec<_>>()}))
        }
        "edges" if a.len()==6=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4],template)?;let k=number(&a[5],100,false)?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let edges=store.graph_edges(&s,&p,false)?;
            let total=edges.len();
            Ok(json!({"scope":scope_json(&s,&p),"total":total,"truncated":total>k,"suggested_edges":false,
                "evidence_authenticated":false,"edges":edges.into_iter().take(k).map(|e|json!({
                    "from":{"kind":e.from.kind,"key":e.from.key},"to":{"kind":e.to.kind,"key":e.to.key},
                    "relation":e.relation.name(),"evidence_sha256":e.evidence_sha256})).collect::<Vec<_>>()}))
        }
        "graph" if a.len()==9=>{
            let s=scope(&a[2],&a[3])?;let p=profile(&a[4],template)?;
            let depth=number(&a[7],8,true)?;let limit=number(&a[8],100,false)?;
            let store=VectorStore::open_readonly(Path::new(&a[1]))?;
            let anchor=Identity{kind:a[5].clone(),key:a[6].clone()};
            let hits=store.graph_walk(&s,&p,&anchor,depth,limit,false)?;
            Ok(json!({"scope":scope_json(&s,&p),"suggested_edges":false,"hits":hits.into_iter().map(|h|json!({"kind":h.identity.kind,"key":h.identity.key,"depth":h.depth,"suggested_path":h.suggested_path})).collect::<Vec<_>>()}))
        }
        _=>Err(USAGE.into()),
    }
}
