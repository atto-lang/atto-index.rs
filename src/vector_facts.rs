//! Narrow, source-bound graph projection of existing facts-v1 declarations
//! and exact unit-local direct calls. Positive evidence only; no completeness,
//! reachability, compiler authentication or runtime execution is claimed.
use crate::{err,facts,vector_snapshot::{graph::{Edge,Node,Provenance,Relation}},vector_entities::SymbolInput,vector_git::{self,FileInput},vector_retrieval::Identity,Result};
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};

pub const TEMPLATE:&str="git-facts-declaration-graph-v2";
const MAX_FACTS:usize=64*1024*1024;
const MAX_SYMBOLS:usize=10_000;
const MAX_EDGES:usize=20_000;

#[derive(Debug)]
pub struct Projection {
    pub symbols:Vec<SymbolInput>,
    pub nodes:Vec<Node>,
    pub edges:Vec<Edge>,
    pub facts_sha256:String,
    pub compiler:String,
    pub compiler_version:String,
    pub compiler_git_sha:Option<String>,
    pub omitted_calls:usize,
}

fn digest(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}
fn id(kind:&str,key:&str)->Identity{Identity{kind:kind.into(),key:key.into()}}
fn field<'a>(r:&'a Value,k:&str)->Result<&'a str>{
    r.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()&&x.len()<=1024&&!x.chars().any(char::is_control))
        .ok_or_else(||format!("invalid graph fact field {k}"))
}
fn local(s:&str)->bool{!s.contains("::")&&!s.starts_with("builtin:")}
fn edge(from:Identity,to:Identity,relation:Relation,digest:&str)->Edge{
    Edge{from,to,relation,suggested:false,evidence_sha256:digest.to_owned()}
}

/// Returns only symbol nodes plus edges; the caller includes the file node
/// and bytes in the same vector/graph publication. The digest identifies the
/// entire supplied fact stream. A fact digest does not authenticate a producer.
pub fn project(file:&FileInput,raw:&str)->Result<Projection>{
    if raw.len()>MAX_FACTS{return Err("fact graph input exceeds budget".into());}
    let unit=facts::parse(raw)?;
    if unit.compiler.trim().is_empty()||unit.compiler_version.trim().is_empty()
        ||unit.compiler.len()>1024||unit.compiler_version.len()>1024
        ||unit.compiler.chars().any(char::is_control)||unit.compiler_version.chars().any(char::is_control)
        {return Err("invalid compiler metadata".into());}
    let symbols=vector_git::declarations_for_file(file,raw)?;
    if symbols.len()>MAX_SYMBOLS{return Err("symbol inventory exceeds budget".into());}
    let receipt=digest(raw.as_bytes());
    let mut identities=BTreeMap::new();
    let mut nodes=Vec::with_capacity(symbols.len());
    let mut edges=BTreeSet::new();
    for sym in &symbols{
        let key:Vec<String>=serde_json::from_str(&sym.key).map_err(err)?;
        if key.len()!=2||key[0]!=file.path||!local(&key[1]){
            return Err("invalid source-local symbol identity".into());
        }
        let identity=id("symbol",&sym.key);
        if identities.insert(key[1].clone(),identity.clone()).is_some(){
            return Err("duplicate source-local symbol identity".into());
        }
        nodes.push(Node{identity:identity.clone(),input_sha256:digest(&sym.bytes),
            provenance:Provenance::Source{path:file.path.clone(),blob:file.blob.clone(),source_sha256:file.source_sha256.clone()}});
        edges.insert(edge(id("file",&file.path),identity,Relation::Defines,&receipt));
    }
    let mut omitted_calls=0usize;
    for row in &unit.records{
        if row.get("kind").and_then(Value::as_str)!=Some("call"){continue;}
        let from=field(row,"fn")?;
        let to=field(row,"callee")?;
        let call_kind=field(row,"call_kind")?;
        let certainty=field(row,"certainty")?;
        if !matches!(call_kind,"call"|"builtin"|"spawn"|"send"|"value")||!matches!(certainty,"EXACT"|"MAY"|"UNKNOWN"){
            return Err("invalid call classification".into());
        }
        let source=identities.get(from).ok_or("missing call owner")?;
        if call_kind=="call"&&certainty=="EXACT"&&local(to)&&from!=to{
            if let Some(target)=identities.get(to){
                edges.insert(edge(source.clone(),target.clone(),Relation::Calls,&receipt));
                if edges.len()>MAX_EDGES{return Err("fact graph edge budget exceeded".into());}
                continue;
            }
        }
        omitted_calls+=1;
    }
    Ok(Projection{symbols,nodes,edges:edges.into_iter().collect(),facts_sha256:receipt,compiler:unit.compiler,compiler_version:unit.compiler_version,
        compiler_git_sha:unit.compiler_git_sha,omitted_calls})
}
