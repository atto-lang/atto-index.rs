//! Typed correlation with the versioned AttoCoverage runtime store.
//! No SQL or filename is accepted from a query caller.
use crate::{err, store::Store, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn hash(v: &Value) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).map_err(err)?)
    ))
}
fn manifest(db: &Connection) -> Result<String> {
    let mut q=db.prepare("SELECT path,sha256,compiler,compiler_version,compiler_git_sha,schema,outcome FROM units ORDER BY path COLLATE BINARY LIMIT 100001").map_err(err)?;
    let rows = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    if rows.is_empty() || rows.len() > 100000 {
        return Err("empty or oversized static manifest".into());
    }
    let mut units = Vec::new();
    for (path, sha, compiler, version, git, schema, outcome) in rows {
        if !hex64(&sha) || outcome != "accepted" || schema != "atto-index-facts-v1" {
            return Err("invalid or rejected static unit; coverage binding unavailable".into());
        }
        units.push((
            path,
            hash(&json!([sha, compiler, version, git, schema, outcome]))?,
        ));
    }
    hash(&json!({"config":"atto-index-facts-v1","units":units}))
}
pub fn manifest_report(store: &Store) -> Result<Value> {
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    let digest = manifest(&tx)?;
    tx.commit().map_err(err)?;
    Ok(
        json!({"static_manifest_sha256":digest,"profile":"atto-index-facts-v1","scope":"declared unit identities; compiler configuration and source authenticity not independently established"}),
    )
}
fn check_runtime(db: &Connection) -> Result<()> {
    let v: u32 = db
        .query_row(
            "SELECT version FROM runtime.cov_schema WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if v != 1 {
        return Err("unsupported runtime coverage schema".into());
    }
    Ok(())
}
pub fn maps(store: &Store, after: &str, limit: u32) -> Result<Value> {
    if (!after.is_empty() && !hex64(after)) || !(1..=100).contains(&limit) {
        return Err("invalid map pagination".into());
    }
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    check_runtime(&tx)?;
    let digest = manifest(&tx)?;
    let mut rows = {
        let mut q=tx.prepare("SELECT map_id,backend,target,source_tree,static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id>?1 ORDER BY map_id LIMIT ?2").map_err(err)?;
        let v=q.query_map(params![after,limit+1],|r|Ok(json!({"map_id":r.get::<_,String>(0)?,"backend":r.get::<_,String>(1)?,"target":r.get::<_,String>(2)?,"source_tree":r.get::<_,String>(3)?,"matches_manifest":r.get::<_,Option<String>>(4)?.as_deref()==Some(digest.as_str())}))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        v
    };
    let truncated = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = rows
        .last()
        .and_then(|r| r["map_id"].as_str())
        .map(str::to_owned);
    tx.commit().map_err(err)?;
    Ok(json!({"maps":rows,"truncated":truncated,"next_after":next}))
}
pub fn gaps(store: &Store, map: &str, after: i64, limit: u32) -> Result<Value> {
    if !hex64(map) || after < -1 || !(1..=100).contains(&limit) {
        return Err("invalid coverage pagination".into());
    }
    let tx = store.conn.unchecked_transaction().map_err(err)?;
    check_runtime(&tx)?;
    let digest = manifest(&tx)?;
    let binding: Option<String> = tx
        .query_row(
            "SELECT static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
            [map],
            |r| r.get(0),
        )
        .map_err(err)?;
    if binding.as_deref() != Some(digest.as_str()) {
        return Err("missing or stale static manifest binding".into());
    }
    let mut rows = {
        let mut q=tx.prepare("SELECT s.ordinal,s.semantic_id,s.kind,s.symbol,s.file,s.line,s.column_no,s.covered,EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 a WHERE a.map_id=s.map_id AND a.ordinal=s.ordinal) FROM runtime.cov_index_sites_v1 s WHERE s.map_id=?1 AND s.ordinal>?2 AND (s.covered=0 OR (s.kind IN ('error','cleanup','ownership','cancellation','actor','resource') AND NOT EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 a WHERE a.map_id=s.map_id AND a.ordinal=s.ordinal))) ORDER BY s.ordinal LIMIT ?3").map_err(err)?;
        let v = q
            .query_map(params![map, after, limit + 1], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, bool>(7)?,
                    r.get::<_, bool>(8)?,
                ))
            })
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        v
    };
    let truncated = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = rows.last().map(|r| r.0);
    let mut gaps = Vec::new();
    for (ordinal, id, kind, symbol, file, line, col, covered, asserted) in rows {
        // Only explicit compiler-issued keys can join; never guess from source positions.
        let mut q=tx.prepare("SELECT 'function',f.key,u.path FROM functions f JOIN units u ON f.unit_id=u.id WHERE f.key=?1 UNION ALL SELECT 'binding',b.key,u.path FROM bindings b JOIN units u ON b.unit_id=u.id WHERE b.key=?1 UNION ALL SELECT 'guard',g.key,u.path FROM guards g JOIN units u ON g.unit_id=u.id WHERE g.key=?1 UNION ALL SELECT 'site',s.key,u.path FROM site_keys s JOIN units u ON s.unit_id=u.id WHERE s.key=?1 LIMIT 2").map_err(err)?;
        let candidates=q.query_map([&id],|r|Ok(json!({"kind":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"unit":r.get::<_,String>(2)?}))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        let mapping = if candidates.len() == 1 {
            "matched"
        } else if candidates.is_empty() {
            "unmapped"
        } else {
            "ambiguous"
        };
        gaps.push(json!({"ordinal":ordinal,"semantic_id":id,"kind":kind,"symbol":symbol,"file":file,"line":line,"column":col,"covered":covered,"has_eligible_assertion":asserted,"mapping":mapping,"static_candidates":candidates}));
    }
    tx.commit().map_err(err)?;
    Ok(
        json!({"map_id":map,"static_manifest_sha256":digest,"gaps":gaps,"truncated":truncated,"next_after":next,"scope":"declared coverage and assertion observations; not an independently supplied contract gate or source attestation"}),
    )
}
