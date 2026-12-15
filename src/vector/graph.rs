//! Immutable graph metadata pinned to one existing vector publication.
//! Evidence digests and provenance are caller assertions, not proof certificates.
use super::{hex, kind, validate, valid_text, Profile, Scope, VectorStore};
use crate::{err, facts, vector_retrieval::Identity, Result};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_NODES: usize = 10_000;
const MAX_EDGES: usize = 20_000;
const MAX_MANIFEST: usize = 16 * 1024 * 1024;
const MAX_VISITS: usize = 100;
const MAX_DEPTH: usize = 8;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS vector_graph_v1 (
  repository TEXT NOT NULL, commit_id TEXT NOT NULL, model TEXT NOT NULL,
  revision TEXT NOT NULL, template TEXT NOT NULL, dimensions INTEGER NOT NULL,
  manifest TEXT NOT NULL CHECK(length(CAST(manifest AS BLOB)) <= 16777216),
  PRIMARY KEY(repository,commit_id,model,revision,template,dimensions),
  FOREIGN KEY(repository,commit_id,model,revision,template,dimensions)
    REFERENCES vector_snapshots_v1 ON DELETE CASCADE
) WITHOUT ROWID;
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Provenance {
    /// File or symbol source identity. Repository and commit come from Scope.
    Source { path: String, blob: String, source_sha256: String },
    /// A file with supplied compiler facts, including empty declaration inventories.
    /// Metadata is asserted by the producer, not independently authenticated.
    SourceFacts { path:String, blob:String, source_sha256:String, facts_sha256:String,
        compiler:String, compiler_version:String, compiler_git_sha:Option<String> },
    /// A selected live file in a direct-parent comparison. The before entry
    /// is absent for an addition. Current blob bytes are rehashed by the CLI.
    HistorySource {path:String, blob:String, source_sha256:String, mode:String,
        before:Option<crate::vector_git::TreeEntry>},
    /// Parent-specific commit provenance; both trees are Git object identities.
    CommitHistory {tree:String,parent:String,parent_tree:String},
    /// Commit message for the pinned commit.
    Commit { tree: String },
    /// Other evidence, e.g. a specification or concept registry record.
    Record { evidence_sha256: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub identity: Identity,
    pub input_sha256: String,
    pub provenance: Provenance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    Defines, Implements, Changes, Tests, Proves, Specifies, DependsOn,
    EquivalentTo, DivergesFrom, SimilarTo, Supersedes, Contradicts, Calls,
}

impl Relation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Defines=>"defines", Self::Implements=>"implements", Self::Changes=>"changes",
            Self::Tests=>"tests", Self::Proves=>"proves", Self::Specifies=>"specifies",
            Self::DependsOn=>"depends_on", Self::EquivalentTo=>"equivalent_to",
            Self::DivergesFrom=>"diverges_from", Self::SimilarTo=>"similar_to",
            Self::Supersedes=>"supersedes", Self::Contradicts=>"contradicts", Self::Calls=>"calls",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "defines"=>Self::Defines,"implements"=>Self::Implements,"changes"=>Self::Changes,
            "tests"=>Self::Tests,"proves"=>Self::Proves,"specifies"=>Self::Specifies,
            "depends_on"=>Self::DependsOn,"equivalent_to"=>Self::EquivalentTo,
            "diverges_from"=>Self::DivergesFrom,"similar_to"=>Self::SimilarTo,
            "supersedes"=>Self::Supersedes,"contradicts"=>Self::Contradicts,"calls"=>Self::Calls,
            _=>return Err("unknown graph relation".into()),
        })
    }
}

/// A relation is either caller-supplied evidence or an inferred suggestion.
/// Neither class constitutes independent proof verification.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edge {
    pub from: Identity,
    pub to: Identity,
    pub relation: Relation,
    pub suggested: bool,
    pub evidence_sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Visit {
    pub identity: Identity,
    pub depth: usize,
    /// True if the selected deterministic shortest path used a suggested edge.
    pub suggested_path: bool,
}

fn id_ok(id: &Identity) -> bool { kind(&id.kind) && valid_text(&id.key) }

fn node_value(n: &Node, s: &Scope<'_>) -> Result<Value> {
    if !id_ok(&n.identity) || !hex(&n.input_sha256,64) { return Err("invalid graph node".into()); }
    let p = match &n.provenance {
        Provenance::Source{path,blob,source_sha256} => {
            facts::validate_unit_path(path)?;
            if path.len()>1024 || !hex(blob,s.commit.len()) || !hex(source_sha256,64) {
                return Err("invalid source provenance".into());
            }
            match n.identity.kind.as_str() {
                "file" if n.identity.key==*path && n.input_sha256==*source_sha256 => {},
                "symbol" => {
                    let key: Vec<String> = serde_json::from_str(&n.identity.key).map_err(err)?;
                    if key.len()!=2 || key[0]!=*path || !valid_text(&key[1])
                        || serde_json::to_string(&key).map_err(err)?!=n.identity.key {
                        return Err("symbol key does not bind source path".into());
                    }
                },
                _=>return Err("source provenance does not match node".into()),
            }
            json!(["source",path,blob,source_sha256])
        }
        Provenance::SourceFacts{path,blob,source_sha256,facts_sha256,compiler,compiler_version,compiler_git_sha} => {
            facts::validate_unit_path(path)?;
            if n.identity.kind!="file" || n.identity.key!=*path || n.input_sha256!=*source_sha256
                || path.len()>1024 || !hex(blob,s.commit.len()) || !hex(source_sha256,64)
                || !hex(facts_sha256,64) || !valid_text(compiler) || !valid_text(compiler_version)
                || compiler.trim().is_empty() || compiler_version.trim().is_empty()
                || compiler_git_sha.as_ref().is_some_and(|x| !(hex(x,40)||hex(x,64))) {
                return Err("invalid compiler fact provenance".into());
            }
            json!(["source_facts",path,blob,source_sha256,facts_sha256,compiler,compiler_version,compiler_git_sha])
        }
        Provenance::HistorySource{path,blob,source_sha256,mode,before} => {
            facts::validate_unit_path(path)?;
            if n.identity.kind!="file"||n.identity.key!=*path||n.input_sha256!=*source_sha256
                ||path.len()>1024||!hex(blob,s.commit.len())||!hex(source_sha256,64)
                ||!matches!(mode.as_str(),"100644"|"100755")
                ||before.as_ref().is_some_and(|e|!hex(&e.blob,s.commit.len())||!matches!(e.mode.as_str(),"100644"|"100755")){
                return Err("invalid history source provenance".into());
            }
            json!(["history_source",path,blob,source_sha256,mode,before.as_ref().map(|e|json!([e.blob,e.mode]))])
        }
        Provenance::CommitHistory{tree,parent,parent_tree} => {
            if n.identity.kind!="commit"||n.identity.key!=s.commit||parent==s.commit
                ||!hex(tree,s.commit.len())||!hex(parent,s.commit.len())||!hex(parent_tree,s.commit.len()){
                return Err("invalid history commit provenance".into());
            }
            json!(["commit_history",tree,parent,parent_tree])
        }
        Provenance::Commit{tree} => {
            if n.identity.kind!="commit" || n.identity.key!=s.commit || !hex(tree,s.commit.len()) {
                return Err("commit provenance does not match scope".into());
            }
            json!(["commit",tree])
        }
        Provenance::Record{evidence_sha256} => {
            if matches!(n.identity.kind.as_str(),"file"|"symbol"|"commit") || !hex(evidence_sha256,64) {
                return Err("invalid record provenance".into());
            }
            json!(["record",evidence_sha256])
        }
    };
    Ok(json!([n.identity.kind,n.identity.key,n.input_sha256,p]))
}

fn edge_ok(e: &Edge) -> bool {
    id_ok(&e.from) && id_ok(&e.to) && e.from!=e.to && hex(&e.evidence_sha256,64)
        && (e.relation!=Relation::SimilarTo || e.suggested)
}

// Enforce consistency of compiler-derived declarations with their persisted
// file receipts. This is internal evidence binding, not producer authentication.
fn fact_bindings(nodes:&[Node],edges:&[Edge])->Result<()> {
    let files:BTreeMap<_,_>=nodes.iter().filter_map(|n|match &n.provenance {
        Provenance::SourceFacts{path,blob,source_sha256,facts_sha256,..} =>
            Some((path.as_str(),(blob.as_str(),source_sha256.as_str(),facts_sha256.as_str()))),
        _=>None,
    }).collect();
    if files.is_empty(){return Ok(());}
    let mut symbols=BTreeMap::new();
    for n in nodes {
        if n.identity.kind!="symbol"{continue;}
        if let Provenance::Source{path,blob,source_sha256}=&n.provenance {
            if let Some(&(expected_blob,expected_source,digest))=files.get(path.as_str()){
                if blob.as_str()!=expected_blob||source_sha256.as_str()!=expected_source {
                    return Err("symbol source does not match compiler file receipt".into());
                }
                symbols.insert(n.identity.clone(),(path.as_str(),digest));
            }
        }
    }
    let mut definitions:BTreeSet<_>=symbols.keys().cloned().collect();
    for e in edges {
        if e.suggested {continue;}
        if e.relation==Relation::Defines {
            if let Some(&(path,digest))=symbols.get(&e.to) {
                if e.from.kind!="file"||e.from.key.as_str()!=path||e.evidence_sha256.as_str()!=digest {
                    return Err("definition edge does not match compiler file receipt".into());
                }
                definitions.remove(&e.to);
            } else if e.from.kind=="file"&&files.contains_key(e.from.key.as_str()) {
                return Err("definition edge lacks matching compiler symbol".into());
            }
        }
        if e.relation==Relation::Calls {
            if let Some(&(path,digest))=symbols.get(&e.from) {
                if symbols.get(&e.to)!=Some(&(path,digest))||e.evidence_sha256!=digest {
                    return Err("local call edge does not match compiler file receipt".into());
                }
            } else if symbols.contains_key(&e.to) {
                return Err("call edge lacks matching compiler caller".into());
            }
        }
    }
    if !definitions.is_empty(){return Err("missing compiler definition edges".into());}
    Ok(())
}

/// Canonical evidence digest for a selected live file relative to a parent.
/// Returns None for unchanged entries. This does not authenticate supplied Git
/// metadata; the caller must derive it from the pinned local object database.
pub fn history_change_digest(s:&Scope<'_>,commit:&Node,file:&Node)->Result<Option<String>>{
    use sha2::{Digest,Sha256};
    node_value(commit,s)?;node_value(file,s)?;
    let Provenance::CommitHistory{tree,parent,parent_tree}=&commit.provenance else{return Err("missing history commit".into());};
    let Provenance::HistorySource{path,blob,source_sha256,mode,before}=&file.provenance else{return Err("missing history file".into());};
    let kind=match before {
        None=>"added",
        Some(e)=>match (e.blob!=*blob,e.mode!=*mode){
            (false,false)=>return Ok(None),(true,false)=>"content",(false,true)=>"mode",(true,true)=>"content_and_mode",
        }
    };
    let payload=json!(["atto-git-history-edge-v1",s.repository,s.commit,tree,parent,parent_tree,path,
        before.as_ref().map(|e|json!([e.blob,e.mode])),[blob,mode],source_sha256,kind]);
    let bytes=serde_json::to_vec(&payload).map_err(err)?;
    Ok(Some(format!("{:x}",Sha256::digest(bytes))))
}

fn history_bindings(s:&Scope<'_>,nodes:&[Node],edges:&[Edge])->Result<()>{
    let mut commits=nodes.iter().filter(|n|matches!(&n.provenance,Provenance::CommitHistory{..}));
    let commit=commits.next();
    if commits.next().is_some(){return Err("multiple history commits".into());}
    let mut expected=BTreeMap::new();
    for file in nodes.iter().filter(|n|matches!(&n.provenance,Provenance::HistorySource{..})){
        let c=commit.ok_or("history file without parent receipt")?;
        if let Some(d)=history_change_digest(s,c,file)?{expected.insert(file.identity.clone(),d);}
    }
    if let Some(c)=commit{
        for e in edges.iter().filter(|e|e.relation==Relation::Changes&&!e.suggested){
            if e.from!=c.identity||expected.remove(&e.to).as_deref()!=Some(e.evidence_sha256.as_str()){
                return Err("history edge differs from parent receipt".into());
            }
        }
        if !expected.is_empty(){return Err("missing history change edges".into());}
    }
    Ok(())
}

pub(super) fn canonical(s: &Scope<'_>, nodes: &[Node], edges: &[Edge]) -> Result<String> {
    if nodes.len()>MAX_NODES || edges.len()>MAX_EDGES { return Err("graph inventory exceeds budget".into()); }
    let mut ns=BTreeMap::new();
    for n in nodes {
        if ns.insert(n.identity.clone(),node_value(n,s)?).is_some() {
            return Err("duplicate graph node".into());
        }
    }
    let mut es=BTreeSet::new();
    let mut triples=BTreeSet::new();
    for e in edges {
        if !edge_ok(e) || !ns.contains_key(&e.from) || !ns.contains_key(&e.to)
            || !triples.insert((&e.from,&e.to,e.relation)) || !es.insert(e) {
            return Err("invalid, duplicate or dangling graph edge".into());
        }
    }
    fact_bindings(nodes,edges)?;
    history_bindings(s,nodes,edges)?;
    let manifest=serde_json::to_string(&json!([
        ns.into_values().collect::<Vec<_>>(),
        es.into_iter().map(|e|json!([e.from.kind,e.from.key,e.to.kind,e.to.key,e.relation.name(),e.suggested,e.evidence_sha256])).collect::<Vec<_>>()
    ])).map_err(err)?;
    if manifest.len()>MAX_MANIFEST { return Err("graph manifest exceeds budget".into()); }
    Ok(manifest)
}

fn load(tx: &Transaction<'_>, s: &Scope<'_>, p: &Profile<'_>) -> Result<String> {
    tx.query_row("SELECT manifest FROM vector_graph_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6",
        params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],|r|r.get(0)).map_err(err)
}

fn arr(v: &Value, len: usize) -> Result<&[Value]> {
    v.as_array().filter(|a|a.len()==len).map(Vec::as_slice).ok_or("invalid stored graph row".into())
}
fn txt(v: &Value) -> Result<String> { v.as_str().map(str::to_owned).ok_or("invalid stored graph string".into()) }
fn parse(raw: &str, s: &Scope<'_>, p: &Profile<'_>) -> Result<(Vec<Node>,Vec<Edge>)> {
    if raw.len()>MAX_MANIFEST { return Err("stored graph exceeds budget".into()); }
    let root: Value=serde_json::from_str(raw).map_err(err)?;
    let pair=arr(&root,2)?;
    let ns=pair[0].as_array().ok_or("invalid stored nodes")?;
    let es=pair[1].as_array().ok_or("invalid stored edges")?;
    if ns.len()>MAX_NODES || es.len()>MAX_EDGES { return Err("stored graph exceeds budget".into()); }
    let mut nodes=Vec::with_capacity(ns.len());
    for n in ns {
        let row=arr(n,4)?;
        let pr=row[3].as_array().ok_or("invalid stored provenance")?;
        let provenance=match pr.first().and_then(Value::as_str) {
            Some("source") if pr.len()==4=>Provenance::Source{path:txt(&pr[1])?,blob:txt(&pr[2])?,source_sha256:txt(&pr[3])?},
            Some("source_facts") if pr.len()==8=>Provenance::SourceFacts{path:txt(&pr[1])?,blob:txt(&pr[2])?,
                source_sha256:txt(&pr[3])?,facts_sha256:txt(&pr[4])?,compiler:txt(&pr[5])?,compiler_version:txt(&pr[6])?,
                compiler_git_sha:if pr[7].is_null(){None}else{Some(txt(&pr[7])?)}},
            Some("history_source") if pr.len()==6=>Provenance::HistorySource{
                path:txt(&pr[1])?,blob:txt(&pr[2])?,source_sha256:txt(&pr[3])?,mode:txt(&pr[4])?,
                before:if pr[5].is_null(){None}else{let row=arr(&pr[5],2)?;Some(crate::vector_git::TreeEntry{blob:txt(&row[0])?,mode:txt(&row[1])?})}},
            Some("commit_history") if pr.len()==4=>Provenance::CommitHistory{tree:txt(&pr[1])?,parent:txt(&pr[2])?,parent_tree:txt(&pr[3])?},
            Some("commit") if pr.len()==2=>Provenance::Commit{tree:txt(&pr[1])?},
            Some("record") if pr.len()==2=>Provenance::Record{evidence_sha256:txt(&pr[1])?},
            _=>return Err("invalid stored provenance".into()),
        };
        nodes.push(Node{identity:Identity{kind:txt(&row[0])?,key:txt(&row[1])?},input_sha256:txt(&row[2])?,provenance});
    }
    let mut edges=Vec::with_capacity(es.len());
    for e in es {
        let row=arr(e,7)?;
        edges.push(Edge{from:Identity{kind:txt(&row[0])?,key:txt(&row[1])?},
            to:Identity{kind:txt(&row[2])?,key:txt(&row[3])?},
            relation:Relation::parse(&txt(&row[4])?)?,suggested:row[5].as_bool().ok_or("invalid evidence class")?,
            evidence_sha256:txt(&row[6])?});
    }
    check_profile_edges(p,&edges)?;
    if canonical(s,&nodes,&edges)?!=raw { return Err("noncanonical stored graph".into()); }
    Ok((nodes,edges))
}

pub(super) fn required(p:&Profile<'_>)->bool {
    p.template==crate::vector_facts::TEMPLATE || p.template.starts_with("raw-git-history-v1:")
}

// Reserved evidence profiles must not return vector/lexical hits if the
// graph is missing or disagrees with the same transaction's inventory.
pub(super) fn require_receipt(tx:&Transaction<'_>,s:&Scope<'_>,p:&Profile<'_>)->Result<()> {
    if required(p) {
        let (nodes,_)=parse(&load(tx,s,p)?,s,p)?;
        check_inventory(tx,s,p,&nodes)?;
    }
    Ok(())
}

// Evidence-specific profiles admit only asserted relationship types whose
// endpoint and receipt rules are implemented for that profile. Suggestions
// are still explicitly distinguished from asserted evidence.
pub(super) fn check_profile_edges(p:&Profile<'_>,edges:&[Edge])->Result<()>{
    for e in edges.iter().filter(|e|!e.suggested){
        let allowed=if p.template==crate::vector_facts::TEMPLATE {
            matches!((e.relation,e.from.kind.as_str(),e.to.kind.as_str()),
                (Relation::Defines,"file","symbol")|(Relation::Calls,"symbol","symbol"))
        } else if p.template.starts_with("raw-git-history-v1:"){
            matches!((e.relation,e.from.kind.as_str(),e.to.kind.as_str()),
                (Relation::Changes,"commit","file"))
        } else {true};
        if !allowed{return Err("asserted edge not supported by evidence profile".into());}
    }
    Ok(())
}

pub(super) fn check_profile(p:&Profile<'_>,nodes:&[Node])->Result<()>{
    let history=p.template.strip_prefix("raw-git-history-v1:");
    let mut count=0;
    for n in nodes {
        match &n.provenance {
            Provenance::CommitHistory{parent,..}=>{
                if history!=Some(parent.as_str()){return Err("history parent differs from profile".into());}
                count+=1;
            },
            Provenance::HistorySource{..}=>{
                if history.is_none(){return Err("history file requires history profile".into());}
            },
            _=>if history.is_some(){return Err("nonhistory node in history profile".into());},
        }
    }
    if history.is_some()&&count!=1{return Err("history profile requires one commit receipt".into());}
    if p.template==crate::vector_facts::TEMPLATE{
        let files:BTreeSet<_>=nodes.iter().filter_map(|n|match &n.provenance{
            Provenance::SourceFacts{path,..}=>Some(path.as_str()),_=>None,
        }).collect();
        for n in nodes{
            match &n.provenance{
                Provenance::Source{path,..} if n.identity.kind=="symbol"&&files.contains(path.as_str())=>{},
                Provenance::SourceFacts{..}|Provenance::Commit{..}=>{},
                _=>return Err("facts profile node lacks compiler source receipt".into()),
            }
        }
    }
    Ok(())
}

fn check_inventory(tx:&Transaction<'_>,s:&Scope<'_>,p:&Profile<'_>,nodes:&[Node])->Result<()> {
    check_profile(p,nodes)?;
    let present:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM vector_snapshots_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6)",
        params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],|r|r.get(0)).map_err(err)?;
    if !present { return Err("missing vector publication".into()); }
    let mut remaining:BTreeMap<_,_>=nodes.iter().map(|n|((n.identity.kind.clone(),n.identity.key.clone()),n.input_sha256.clone())).collect();
    let mut stmt=tx.prepare("SELECT kind,entity_key,input_sha256 FROM vector_entries_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6 LIMIT ?7").map_err(err)?;
    let mut rows=stmt.query(params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,(nodes.len()+1) as i64]).map_err(err)?;
    while let Some(row)=rows.next().map_err(err)? {
        let key=(row.get::<_,String>(0).map_err(err)?,row.get::<_,String>(1).map_err(err)?);
        let digest:String=row.get(2).map_err(err)?;
        if remaining.remove(&key).as_deref()!=Some(digest.as_str()) { return Err("graph/vector inventory mismatch".into()); }
    }
    if !remaining.is_empty() { return Err("graph/vector inventory mismatch".into()); }
    Ok(())
}

pub(super) fn check_inputs(inputs:&[super::Input<'_>],nodes:&[Node])->Result<()> {
    use sha2::{Digest,Sha256};
    if inputs.len()!=nodes.len() || inputs.len()>MAX_NODES { return Err("graph/input inventory mismatch".into()); }
    let mut expected:BTreeMap<_,_>=nodes.iter().map(|n|((n.identity.kind.as_str(),n.identity.key.as_str()),n.input_sha256.as_str())).collect();
    let mut total=0usize;
    for input in inputs {
        if input.bytes.len()>super::MAX_INPUT { return Err("graph input exceeds budget".into()); }
        total+=input.bytes.len();
        if total>super::MAX_INPUT_TOTAL { return Err("graph input budget exceeded".into()); }
        let digest=format!("{:x}",Sha256::digest(input.bytes));
        if expected.remove(&(input.kind,input.key))!=Some(digest.as_str()) { return Err("graph/input digest mismatch".into()); }
    }
    if !expected.is_empty() { return Err("graph/input inventory mismatch".into()); }
    Ok(())
}

pub(super) fn publish_tx(tx:&Transaction<'_>,s:&Scope<'_>,p:&Profile<'_>,nodes:&[Node],raw:&str)->Result<()> {
        check_inventory(tx,s,p,nodes)?;
        let previous:Option<String>=tx.query_row("SELECT manifest FROM vector_graph_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6",
            params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],|r|r.get(0)).optional().map_err(err)?;
        match previous {
            Some(old) if old==raw=>{},
            Some(_)=>return Err("conflicting graph publication".into()),
            None=>{tx.execute("INSERT INTO vector_graph_v1 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,raw]).map_err(err)?;},
        }
    Ok(())
}

impl VectorStore {
    /// Publish complete immutable graph metadata for an already published
    /// vector snapshot. A missing graph is distinct from an empty graph.
    /// This second transaction does not make vector+graph publication atomic.
    pub fn publish_graph(&mut self,s:&Scope<'_>,p:&Profile<'_>,nodes:&[Node],edges:&[Edge])->Result<()> {
        validate(s,p)?;
        check_profile(p,nodes)?;
        check_profile_edges(p,edges)?;
        let raw=canonical(s,nodes,edges)?;
        let tx=self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        publish_tx(&tx,s,p,nodes,&raw)?;
        tx.commit().map_err(err)
    }

    /// Read graph provenance for the exact scope/profile.
    pub fn graph_nodes(&self,s:&Scope<'_>,p:&Profile<'_>)->Result<Vec<Node>> {
        validate(s,p)?;
        let tx=self.db.unchecked_transaction().map_err(err)?;
        let (nodes,_)=parse(&load(&tx,s,p)?,s,p)?;
        check_inventory(&tx,s,p,&nodes)?;
        tx.commit().map_err(err)?;
        Ok(nodes)
    }

    /// Read the typed edges and evidence digests without upgrading trust.
    pub fn graph_edges(&self,s:&Scope<'_>,p:&Profile<'_>,include_suggested:bool)->Result<Vec<Edge>> {
        validate(s,p)?;
        let tx=self.db.unchecked_transaction().map_err(err)?;
        let (nodes,mut edges)=parse(&load(&tx,s,p)?,s,p)?;
        check_inventory(&tx,s,p,&nodes)?;
        if !include_suggested { edges.retain(|e| !e.suggested); }
        tx.commit().map_err(err)?;
        Ok(edges)
    }

    /// Directed BFS, no cross-scope traversal. Suggested edges are opt-in.
    /// On budget overflow reject, rather than returning a silently partial graph.
    pub fn graph_walk(&self,s:&Scope<'_>,p:&Profile<'_>,anchor:&Identity,depth:usize,limit:usize,include_suggested:bool)->Result<Vec<Visit>> {
        validate(s,p)?;
        if !id_ok(anchor) || depth>MAX_DEPTH || !(1..=MAX_VISITS).contains(&limit) {
            return Err("invalid graph walk budget".into());
        }
        let tx=self.db.unchecked_transaction().map_err(err)?;
        let visits=walk_tx(&tx,s,p,anchor,depth,limit,include_suggested)?;
        tx.commit().map_err(err)?;
        Ok(visits)
    }

    /// Two-channel retrieval combining exact vector search and graph traversal
    /// from an explicit anchor under one read transaction. No implicit inference
    /// of an anchor, lexical channel or cross-repository expansion.
    pub fn hybrid_graph_search(&self,s:&Scope<'_>,p:&Profile<'_>,query:&[f32],anchor:&Identity,depth:usize,k:usize,include_suggested:bool)->Result<Vec<crate::vector_retrieval::Ranked>> {
        validate(s,p)?;
        if !id_ok(anchor) || depth>MAX_DEPTH || !(1..=MAX_VISITS).contains(&k) {
            return Err("invalid hybrid search budget".into());
        }
        let tx=self.db.unchecked_transaction().map_err(err)?;
        let vector=Self::search_tx(&tx,s,p,query,MAX_VISITS,Some((&anchor.kind,&anchor.key)))?;
        let graph=walk_tx(&tx,s,p,anchor,depth,MAX_VISITS,include_suggested)?;
        let v:Vec<_>=vector.into_iter().map(|h|Identity{kind:h.kind,key:h.key}).collect();
        let g:Vec<_>=graph.into_iter().map(|h|h.identity).collect();
        let ranked=crate::vector_retrieval::fuse(&[&v,&g],k)?;
        tx.commit().map_err(err)?;
        Ok(ranked)
    }
}

pub(super) fn walk_tx(tx:&Transaction<'_>,s:&Scope<'_>,p:&Profile<'_>,anchor:&Identity,depth:usize,limit:usize,include_suggested:bool)->Result<Vec<Visit>> {
        let (nodes,edges)=parse(&load(tx,s,p)?,s,p)?;
        check_inventory(tx,s,p,&nodes)?;
        if !nodes.iter().any(|n| &n.identity==anchor) { return Err("missing graph anchor".into()); }
        let mut adj:BTreeMap<Identity,Vec<&Edge>>=BTreeMap::new();
        for e in &edges {
            if include_suggested || !e.suggested { adj.entry(e.from.clone()).or_default().push(e); }
        }
        for list in adj.values_mut() { list.sort_by(|a,b|a.suggested.cmp(&b.suggested).then_with(||a.cmp(b))); }
        let mut seen=BTreeSet::from([anchor.clone()]);
        let mut queue=VecDeque::from([(anchor.clone(),0,false)]);
        let mut visits=Vec::new();
        while let Some((id,d,suggested))=queue.pop_front() {
            if d!=0 { visits.push(Visit{identity:id.clone(),depth:d,suggested_path:suggested}); }
            if d==depth { continue; }
            if let Some(list)=adj.get(&id) {
                for e in list {
                    if seen.insert(e.to.clone()) {
                        if seen.len()-1>limit { return Err("graph walk exceeds visit budget".into()); }
                        queue.push_back((e.to.clone(),d+1,suggested||e.suggested));
                    }
                }
            }
        }
        Ok(visits)
}
