//! Bounded proposed escape sidecar and SQLite publication. The input is an
//! asserted compiler graph, not proof of its origin or completeness.
use crate::{err, Result, store::Store, escape_manifest::current_scope_in_snapshot};
use crate::escape_reference::{AllocationKind, Boundary, Coverage, EscapeRanks,
    EscapeSnapshotIdentity, EscapeExplanation, verify_bound_exposure_certificate,
    explain_exposure};
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_NODES: usize = 65_536;
const MAX_EDGES: usize = 262_144;
const SCHEMA: &str = "atto-escape-sidecar-v1-proposed";

struct Sidecar {
    owner: String,
    identity: EscapeSnapshotIdentity,
    coverage: Coverage,
    ids: Vec<[u8; 32]>,
    nodes: Vec<AllocationKind>,
    edges: Vec<(usize, usize)>,
    roots: Vec<(usize, Boundary)>,
    ranks: Vec<EscapeRanks>,
    digest: [u8; 32],
}
fn array(v: &Value, len: usize) -> Result<&[Value]> {
    let a = v.as_array().ok_or("expected escape array")?;
    if a.len() != len { return Err("escape array arity mismatch".into()); }
    Ok(a)
}
fn bounded(v: &Value, limit: usize) -> Result<&[Value]> {
    let a = v.as_array().ok_or("expected escape array")?;
    if a.len() > limit { return Err("escape sidecar inventory budget".into()); }
    Ok(a)
}
fn text(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| "expected escape string".into())
}
fn number(v: &Value) -> Result<usize> {
    usize::try_from(v.as_u64().ok_or("expected escape unsigned integer")?).map_err(err)
}
fn hex(v: &Value) -> Result<[u8; 32]> {
    let s = text(v)?;
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("invalid escape digest".into());
    }
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2*i..2*i+2],16).map_err(err)?;
    }
    Ok(out)
}
fn boundary(v: &Value) -> Result<Boundary> {
    match number(v)? {
        1=>Ok(Boundary::Return), 2=>Ok(Boundary::LongerLivedStore),
        4=>Ok(Boundary::Suspension), 8=>Ok(Boundary::ActorOrTask),
        16=>Ok(Boundary::ForeignOrOpaque), 32=>Ok(Boundary::Unknown),
        64=>Ok(Boundary::Deferred), _=>Err("unknown singleton escape boundary".into()),
    }
}
fn parse(input: &str) -> Result<Sidecar> {
    if input.len() > MAX_BYTES { return Err("escape sidecar byte budget".into()); }
    let value: Value = serde_json::from_str(input).map_err(err)?;
    // Array-only format: no ambiguous duplicate object fields.
    let a = array(&value, 9)?;
    if text(&a[0])? != SCHEMA { return Err("unsupported escape sidecar schema".into()); }
    let owner = text(&a[1])?;
    if owner.is_empty() || owner.len()>1024 || owner.chars().any(char::is_control) {
        return Err("invalid escape owner".into());
    }
    let id = array(&a[2],3)?;
    let identity = EscapeSnapshotIdentity {source_manifest:hex(&id[0])?,
        producer_identity:hex(&id[1])?,analysis_scope:hex(&id[2])?};
    let coverage = match text(&a[3])? {
        "complete"=>Coverage::CompleteGraph, "partial"=>Coverage::PartialGraph,
        _=>return Err("invalid escape coverage".into()),
    };
    let mut ids=Vec::new(); let mut nodes=Vec::new();
    for n in bounded(&a[4],MAX_NODES)? {
        let n=array(n,2)?; ids.push(hex(&n[0])?);
        nodes.push(match text(&n[1])? {
            "CLASS"=>AllocationKind::Class, "STRUCT"=>AllocationKind::Struct,
            "CLOSURE"=>AllocationKind::Closure, "CAPTURE_CELL"=>AllocationKind::CaptureCell,
            _=>return Err("unknown escape allocation kind".into()),
        });
    }
    let mut edges=Vec::new();
    for e in bounded(&a[5],MAX_EDGES)? {
        let e=array(e,2)?; edges.push((number(&e[0])?,number(&e[1])?));
    }
    let mut roots=Vec::new();
    for r in bounded(&a[6],MAX_EDGES)? {
        let r=array(r,2)?; roots.push((number(&r[0])?,boundary(&r[1])?));
    }
    let mut ranks=Vec::new();
    for r in bounded(&a[7],MAX_NODES)? {
        let r=array(r,7)?; let mut row=[None;7];
        for (i,v) in r.iter().enumerate() {
            if !v.is_null() { row[i]=Some(u32::try_from(number(v)?).map_err(err)?); }
        }
        ranks.push(row);
    }
    Ok(Sidecar {owner:owner.to_owned(),identity,coverage,ids,nodes,edges,roots,ranks,digest:hex(&a[8])?})
}
impl Sidecar {
    fn check(&self, current: EscapeSnapshotIdentity) -> Result<()> {
        if self.identity != current {return Err("escape sidecar stale or foreign snapshot".into());}
        verify_bound_exposure_certificate(current,&self.ids,&self.nodes,&self.edges,
            &self.roots,self.coverage,self.digest,&self.ranks)?;
        Ok(())
    }
}
/// Publish one graph for the current owner and snapshot. A conflicting graph
/// at the same snapshot is an error, not last-writer-wins. Deferred transaction
/// upgrade failure also rejects publication, without overwriting a newer view.
pub fn publish(store: &Store, input: &str) -> Result<()> {
    let graph=parse(input)?;
    let tx=store.conn.unchecked_transaction().map_err(err)?;
    let current=current_scope_in_snapshot(store,&graph.owner)?;
    graph.check(current)?;
    let generation=store.generation()?;
    let previous:Option<(i64,Option<String>)>=tx.query_row(
        "SELECT generation,CASE WHEN length(CAST(payload AS BLOB))<=?2 THEN payload ELSE NULL END FROM escape_sidecar_v1 WHERE owner=?1",
        params![graph.owner,MAX_BYTES as i64],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    if let Some((old_generation,payload))=previous {
        let payload=payload.ok_or("stored escape sidecar byte budget")?;
        if old_generation==generation {
            let old=parse(&payload)?;
            if old.owner!=graph.owner {return Err("escape sidecar owner mismatch".into());}
            old.check(current)?;
            if old.digest!=graph.digest {return Err("divergent escape graph for current snapshot".into());}
            tx.commit().map_err(err)?;
            return Ok(());
        }
        if old_generation>generation {return Err("escape sidecar generation ahead of facts".into());}
    }
    tx.execute("INSERT INTO escape_sidecar_v1(owner,generation,payload) VALUES(?1,?2,?3)
        ON CONFLICT(owner) DO UPDATE SET generation=excluded.generation,payload=excluded.payload",
        params![graph.owner,generation,input]).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(())
}

/// Query by stable ID, verifying current identity and the stored graph within
/// one transaction. Results describe asserted may-exposure only.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum StableExplanation {
    RetentionPath(Vec<[u8;32]>),
    PartialCoverage,
    NoKnownPath { partial: bool },
}

pub fn explain(store:&Store,owner:&str,id:[u8;32],boundary:Boundary)->Result<StableExplanation>{
    store.read_snapshot(|s|{
        let current=current_scope_in_snapshot(s,owner)?;
        let payload:String=s.conn.query_row(
            "SELECT payload FROM escape_sidecar_v1 WHERE owner=?1 AND generation=?2
             AND length(CAST(payload AS BLOB))<=?3",
            params![owner,s.generation()?,MAX_BYTES as i64],|r|r.get(0)).map_err(err)?;
        let graph=parse(&payload)?;
        if graph.owner!=owner {return Err("escape sidecar owner mismatch".into());}
        graph.check(current)?;
        let target=graph.ids.iter().position(|x|*x==id).ok_or("unknown escape allocation identity")?;
        Ok(match explain_exposure(&graph.nodes,&graph.edges,&graph.roots,graph.coverage,
            &graph.ranks,target,boundary)? {
            EscapeExplanation::RetentionPath(path)=>StableExplanation::RetentionPath(
                path.into_iter().map(|i|graph.ids[i]).collect()),
            EscapeExplanation::PartialCoverage=>StableExplanation::PartialCoverage,
            EscapeExplanation::NoKnownPath{partial}=>StableExplanation::NoKnownPath{partial},
        })
    })
}
