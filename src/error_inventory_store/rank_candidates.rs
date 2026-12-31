//! Opaque UNVERIFIED candidate storage. Never grants proof authority.
use super::*;

/// Parent identities must be obtained from the same current fact snapshot.
/// Epochs are local to one database incarnation; do not reuse across restores.
pub struct RankParent<'a> {
    pub unit: &'a str,
    pub profile: Profile,
    pub generation: i64,
    pub graph: &'a str,
    pub root: &'a SiteKey,
    pub boundary: BoundaryKind,
    pub path: &'a str,
    pub obligations: &'a str,
}
impl<'a> RankParent<'a> {
    fn scope(&self) -> PathScope<'a> {
        PathScope {
            unit: self.unit,
            profile: self.profile,
            generation: self.generation,
            expected_graph: self.graph,
            root: self.root,
            boundary: self.boundary,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankCandidate {
    pub epoch: i64,
    pub mir_sha256: String,
    pub candidate_sha256: String,
    pub wire: Vec<u8>,
}
impl RankCandidate {
    pub fn proof_available(&self) -> bool { false }
    pub fn status(&self) -> &'static str { "UNVERIFIED" }
}

fn hex_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// Re-decode the full parent chain in the caller's transaction/snapshot.
fn bound_epoch(db: &Connection, p: &RankParent<'_>) -> Result<(i64, i64)> {
    let (binding, path) = obligation_parent(db,p.scope(),p.path)?;
    let (parent,digest,wire) = saved_obligations(db,binding.unit_id,p.root,p.boundary)?
        .ok_or("missing parent obligations")?;
    if parent != p.path || digest != p.obligations {
        return Err("stale rank parent obligations".into());
    }
    let inv = PathObligations::decode(&wire,&path)?;
    if inv.wire_sha256() != digest { return Err("stored obligation digest mismatch".into()); }
    let epoch:i64 = db.query_row(
        "SELECT epoch FROM error_rank_epoch_v1 WHERE unit_id=?1 AND module_id=?2 AND declaration_id=?3 AND boundary=?4",
        params![binding.unit_id,p.root.module as i64,p.root.declaration as i64,boundary_label(p.boundary)],
        |row| row.get(0)).map_err(err)?;
    if epoch <= 0 { return Err("invalid rank epoch".into()); }
    Ok((binding.unit_id,epoch))
}

fn load(db:&Connection, epoch:i64) -> Result<Option<RankCandidate>> {
    let row:Option<(String,String,Vec<u8>,String)> = db.query_row(
        "SELECT mir_sha256,candidate_sha256,
         CASE WHEN typeof(wire)='blob' AND length(wire) BETWEEN 1 AND 65536 THEN wire ELSE NULL END,status
         FROM error_rank_candidate_v1 WHERE epoch=?1",
        [epoch], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(err)?;
    let Some((mir,digest,wire,status))=row else {return Ok(None);};
    if status!="UNVERIFIED" || !hex_digest(&mir) || !hex_digest(&digest)
        || crate::update::hex_sha256(&wire)!=digest {
        return Err("invalid stored rank candidate".into());
    }
    Ok(Some(RankCandidate{epoch,mir_sha256:mir,candidate_sha256:digest,wire}))
}

/// Discover a committed epoch only after current parent validation.
pub fn discover_epoch(store:&Store, p:&RankParent<'_>) -> Result<i64> {
    store.read_snapshot(|s| Ok(bound_epoch(&s.conn,p)?.1))
}

/// A missing candidate at the exact current epoch is absence, never proof.
/// A stale pin, including a missing parent, is an error.
pub fn read(store:&Store,p:&RankParent<'_>,expected_epoch:i64) -> Result<Option<RankCandidate>> {
    store.read_snapshot(|s| {
        let (_,epoch)=bound_epoch(&s.conn,p)?;
        if epoch!=expected_epoch {return Err("stale rank epoch".into());}
        load(&s.conn,epoch)
    })
}

/// One immutable candidate per committed epoch. Exact retries are idempotent.
/// No candidate can be replaced by this API. MIR digest is caller-supplied
/// metadata, not authenticated compiler evidence; wire is bounded opaque bytes.
pub fn publish(store:&mut Store,p:&RankParent<'_>,expected_epoch:i64,mir:&str,wire:&[u8])
    -> Result<RankCandidate> {
    if !hex_digest(mir) || wire.is_empty() || wire.len()>65536 {
        return Err("invalid rank candidate shape".into());
    }
    let digest=crate::update::hex_sha256(wire);
    let tx=store.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let (id,epoch)=bound_epoch(&tx,p)?;
    if epoch!=expected_epoch {return Err("stale rank epoch".into());}
    if let Some(old)=load(&tx,epoch)? {
        if old.mir_sha256!=mir || old.candidate_sha256!=digest || old.wire.as_slice()!=wire {
            return Err("rank candidate already published".into());
        }
        tx.commit().map_err(err)?;
        return Ok(old);
    }
    let changed=tx.execute(include_str!("../../schema/error_rank_candidate_insert_v1.sql"),
        params![epoch,id,p.root.module as i64,p.root.declaration as i64,boundary_label(p.boundary),
            mir,digest,wire,p.obligations]).map_err(err)?;
    if changed!=1 {return Err("rank candidate publication lost pin".into());}
    let candidate=load(&tx,epoch)?.ok_or("missing published rank candidate")?;
    if candidate.mir_sha256!=mir || candidate.candidate_sha256!=digest || candidate.wire.as_slice()!=wire {
        return Err("rank candidate readback mismatch".into());
    }
    tx.commit().map_err(err)?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{facts::Unit,ingest::replace_unit};

    #[test]
    fn rank_publication_exact_pins_and_immutable_retries() {
        let unit="src/calls.atto";let source="fixture\n";let profile=Profile::Compatibility;
        let mut s=Store::open_memory().unwrap();
        let facts=Unit{path:unit.into(),dependencies:Vec::new(),sha256:crate::update::hex_sha256(source.as_bytes()),
            compiler:"test".into(),compiler_version:"1".into(),compiler_git_sha:None,outcome:"accepted".into(),
            diagnostic:None,lines:1,records:vec![]};
        replace_unit(&mut s,&facts,Some(source),8,0).unwrap();
        let generation=s.generation().unwrap();
        let g=super::super::publish(&mut s,unit,profile,generation,None,
            include_bytes!("../../tests/fixtures/error-calls-sites-v1.tsv"),
            include_bytes!("../../tests/fixtures/error-calls-v1.tsv")).unwrap();
        let root=current(&s,unit,profile,generation).unwrap().unwrap().graph.lexical().sites()[0].key.clone();
        let graph=&g.graph_sha256;let boundary=BoundaryKind::Closed;
        let scope=PathScope{unit,profile,generation,expected_graph:graph,root:&root,boundary};
        let path_wire=format!("atto-path-outcomes-v1\t{graph}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tTHROW\t1\nN\t1\tRETURN\nZ\t2\t1\n");
        let p=publish_path(&mut s,scope,None,path_wire.as_bytes()).unwrap();
        let path=&p.wire_sha256;let nominal="a".repeat(64);
        let wire=format!("atto-path-obligations-v1\t{path}\tPARTIAL\nO\t0\t0\tTHROW\t{nominal}\nN\t0\tISSUE\t0\nN\t1\tRETURN\nZ\t1\t2\n");
        let o=publish_obligations(&mut s,scope,path,None,wire.as_bytes()).unwrap();
        let obligations=&o.obligation_sha256;
        let pin=RankParent{unit,profile,generation,graph,root:&root,boundary,path,obligations};
        let epoch=discover_epoch(&s,&pin).unwrap();
        assert!(read(&s,&pin,epoch).unwrap().is_none());
        assert!(publish(&mut s,&pin,epoch,&nominal,b"").is_err());
        assert!(publish(&mut s,&pin,epoch,"invalid",b"rank").is_err());
        let c=publish(&mut s,&pin,epoch,&nominal,b"rank").unwrap();
        assert!(!c.proof_available());
        assert_eq!(c.status(),"UNVERIFIED");
        assert_eq!(c,publish(&mut s,&pin,epoch,&nominal,b"rank").unwrap());
        assert!(publish(&mut s,&pin,epoch,&nominal,b"different").is_err());
        assert_eq!(read(&s,&pin,epoch).unwrap().unwrap(),c);
        let replacement=wire.replace(&nominal,&"b".repeat(64));
        let newer=publish_obligations(&mut s,scope,path,Some(obligations),replacement.as_bytes()).unwrap();
        assert!(read(&s,&pin,epoch).is_err());
        publish_obligations(&mut s,scope,path,Some(&newer.obligation_sha256),wire.as_bytes()).unwrap();
        let fresh=discover_epoch(&s,&pin).unwrap();
        assert!(fresh>epoch);
        assert!(read(&s,&pin,epoch).is_err());
        assert!(publish(&mut s,&pin,epoch,&nominal,b"rank").is_err());
        assert!(read(&s,&pin,fresh).unwrap().is_none());
        assert_eq!(publish(&mut s,&pin,fresh,&nominal,b"rank").unwrap().epoch,fresh);
        assert_eq!(s.generation().unwrap(),generation);
    }
}
