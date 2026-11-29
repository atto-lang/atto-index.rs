//! Read-only correlation of static facts with AttoCoverage v1 observations.
use crate::{Index, Result, invalid, read_status};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value,json};
use sha2::{Sha256,Digest};
use std::{path::Path,time::Duration};

#[derive(Serialize)]
struct CanonicalManifest { config:String, units:Vec<(String,String)> }

fn manifest(db:&Connection)->Result<String> {
    let status=read_status(db)?;
    let mut stmt=db.prepare("SELECT id,fingerprint FROM units ORDER BY id COLLATE BINARY LIMIT 100001")?;
    let units=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if units.len()>100000 {return Err(invalid("manifest unit budget exceeded"));}
    Ok(format!("{:x}",Sha256::digest(serde_json::to_vec(&CanonicalManifest{config:status.config,units})?)))
}
fn valid_digest(s:&str)->bool {
    s.len()==64 && s.bytes().all(|b|b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
impl Index {
    pub fn coverage_manifest(&mut self)->Result<String> {
        let tx=self.db.transaction()?;
        let id=manifest(&tx)?;
        tx.commit()?;
        Ok(id)
    }
    /// Only an operator may select the runtime DB at startup, not MCP callers.
    pub fn open_runtime(&mut self,path:&Path)->Result<()> {
        let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None,"query_only","ON")?;
        db.pragma_update(None,"trusted_schema","OFF")?;
        let version:u32=db.query_row("SELECT version FROM cov_schema WHERE singleton=1",[],|r|r.get(0))?;
        if version!=1 {return Err(invalid("unsupported coverage schema"));}
        db.prepare("SELECT static_manifest_sha256 FROM cov_index_maps_v1 LIMIT 0")?;
        db.prepare("SELECT covered FROM cov_index_sites_v1 LIMIT 0")?;
        self.runtime=Some(db);
        Ok(())
    }
    /// Static and runtime each hold a read snapshot. The explicit manifest
    /// digest binds them; no claim of an atomic cross-database commit.
    pub fn coverage_gaps(&mut self,map:&str,after:i64,limit:u32)->Result<Value> {
        if !valid_digest(map) || after< -1 || !(1..=100).contains(&limit) {
            return Err(invalid("invalid map ID or pagination"));
        }
        let runtime=self.runtime.as_mut().ok_or_else(||invalid("runtime index not configured"))?;
        let st=self.db.transaction()?;
        let rt=runtime.transaction()?;
        let snapshot=read_status(&st)?;
        let digest=manifest(&st)?;
        let (binding,backend,target,tree):(Option<String>,String,String,String)=rt.query_row(
            "SELECT static_manifest_sha256,backend,target,source_tree FROM cov_index_maps_v1 WHERE map_id=?1",
            [map],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        if binding.as_deref()!=Some(digest.as_str()) {
            return Err(invalid("coverage map missing or mismatching static manifest binding"));
        }
        let mut sites={
            let mut q=rt.prepare("SELECT ordinal,semantic_id,kind,symbol,file,line,column_no FROM cov_index_sites_v1 WHERE map_id=?1 AND covered=0 AND ordinal>?2 ORDER BY ordinal LIMIT ?3")?;
            let rows=q.query_map(params![map,after,limit+1],|r|Ok((
                r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
                r.get::<_,String>(4)?,r.get::<_,u32>(5)?,r.get::<_,u32>(6)?
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let truncated=sites.len()>limit as usize;
        sites.truncate(limit as usize);
        let next_after=sites.last().map(|s|s.0);
        let mut gaps=Vec::new();
        for (ordinal,id,kind,symbol,file,line,column) in sites {
            let node=st.query_row("SELECT id,owner,kind,name,evidence FROM nodes WHERE id=?1",[&id],|r|
                Ok(json!({"id":r.get::<_,String>(0)?,"owner":r.get::<_,String>(1)?,
                "kind":r.get::<_,String>(2)?,"name":r.get::<_,String>(3)?,"evidence":r.get::<_,String>(4)?}))).optional()?;
            gaps.push(json!({"ordinal":ordinal,"semantic_id":id,"kind":kind,"symbol":symbol,"file":file,
                "line":line,"column":column,"static_node":node,"mapping":if node.is_some(){"matched"}else{"unmapped"}}));
        }
        let (runs,eligible):(i64,i64)=rt.query_row(
            "SELECT COUNT(*),COALESCE(SUM(CASE WHEN complete=1 AND passed=1 AND lost_events='0' THEN 1 ELSE 0 END),0) FROM cov_runs WHERE map_id=?1",
            [map],|r|Ok((r.get(0)?,r.get(1)?)))?;
        rt.commit()?;
        st.commit()?;
        Ok(json!({"snapshot":snapshot,"static_manifest_sha256":digest,"map_id":map,"backend":backend,
            "target":target,"source_tree":tree,"runs":runs,"eligible_runs":eligible,
            "gaps":gaps,"truncated":truncated,"next_after":next_after,
            "semantics":"declared_manifest_and_site_identity_match_not_source_attestation_or_execution_path_proof"}))
    }
}
