//! Scope-local FTS5 over entity keys. No persisted source text or global BM25
//! statistics. This reference implementation builds a bounded ephemeral index.
use super::{err, graph, kind, row_limit, valid_text, validate, Profile, Scope, VectorStore};
use crate::{vector_retrieval::{fuse, Identity, Ranked}, Result};
use rusqlite::{params, Connection, Transaction};

const MAX_QUERY:usize=4096;
const MAX_TERMS:usize=32;
const MAX_K:usize=100;

/// Literal Unicode alphanumeric query tokens joined by OR. No user FTS syntax.
fn expression(query:&str)->Result<String> {
    if query.len()>MAX_QUERY { return Err("lexical query exceeds budget".into()); }
    let tokens:Vec<_>=query.split(|c:char|!c.is_alphanumeric()).filter(|s|!s.is_empty()).collect();
    if tokens.is_empty() || tokens.len()>MAX_TERMS { return Err("invalid lexical term inventory".into()); }
    Ok(tokens.iter().map(|t|format!("\"{t}\"")).collect::<Vec<_>>().join(" OR "))
}

fn lexical_tx(tx:&Transaction<'_>,s:&Scope<'_>,p:&Profile<'_>,expr:&str,exclude:Option<&Identity>,k:usize)->Result<Vec<Identity>> {
    graph::require_receipt(tx,s,p)?;
    let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM vector_snapshots_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6)",
        params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],|r|r.get(0)).map_err(err)?;
    if !exists { return Err("missing vector publication".into()); }
    // One scope per FTS database: unrelated repositories cannot change BM25.
    let mut fts=Connection::open_in_memory().map_err(err)?;
    fts.execute_batch("CREATE VIRTUAL TABLE keys USING fts5(kind UNINDEXED, entity_key, tokenize='unicode61');").map_err(err)?;
    {
        let write=fts.transaction().map_err(err)?;
        {
            let mut insert=write.prepare("INSERT INTO keys(kind,entity_key) VALUES (?1,?2)").map_err(err)?;
            let mut stmt=tx.prepare("SELECT kind,entity_key FROM vector_entries_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6 LIMIT ?7").map_err(err)?;
            let cap=row_limit(p.dimensions);
            let mut rows=stmt.query(params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,(cap+1) as i64]).map_err(err)?;
            let mut count=0;
            while let Some(row)=rows.next().map_err(err)? {
                count+=1;
                if count>cap { return Err("lexical inventory exceeds budget".into()); }
                let id=Identity{kind:row.get(0).map_err(err)?,key:row.get(1).map_err(err)?};
                if !kind(&id.kind)||!valid_text(&id.key) { return Err("invalid lexical identity".into()); }
                if exclude!=Some(&id) { insert.execute(params![id.kind,id.key]).map_err(err)?; }
            }
        }
        write.commit().map_err(err)?;
    }
    let mut stmt=fts.prepare("SELECT kind,entity_key FROM keys WHERE keys MATCH ?1 ORDER BY bm25(keys),kind COLLATE BINARY,entity_key COLLATE BINARY LIMIT ?2").map_err(err)?;
    let mut rows=stmt.query(params![expr,k as i64]).map_err(err)?;
    let mut out=Vec::new();
    while let Some(row)=rows.next().map_err(err)? {
        out.push(Identity{kind:row.get(0).map_err(err)?,key:row.get(1).map_err(err)?});
    }
    Ok(out)
}

impl VectorStore {
    /// Search entity keys, not source contents. Pinned scope/profile only.
    pub fn lexical_search(&self,s:&Scope<'_>,p:&Profile<'_>,query:&str,k:usize)->Result<Vec<Identity>> {
        validate(s,p)?;
        if !(1..=MAX_K).contains(&k) { return Err("invalid lexical result limit".into()); }
        let expr=expression(query)?;
        let tx=self.db.unchecked_transaction().map_err(err)?;
        let hits=lexical_tx(&tx,s,p,&expr,None,k)?;
        tx.commit().map_err(err)?;
        Ok(hits)
    }

    /// Fuse vector and lexical channels, optionally adding an explicitly
    /// anchored graph channel. No graph query is attempted without an anchor.
    pub fn hybrid_search(&self,s:&Scope<'_>,p:&Profile<'_>,query:&str,vector:&[f32],k:usize,anchor:Option<&Identity>,depth:usize,include_suggested:bool)->Result<Vec<Ranked>> {
        validate(s,p)?;
        if !(1..=MAX_K).contains(&k) || depth>8
            || anchor.is_some_and(|a|!kind(&a.kind)||!valid_text(&a.key)) {
            return Err("invalid hybrid search budget".into());
        }
        let expr=expression(query)?;
        let tx=self.db.unchecked_transaction().map_err(err)?;
        let v:Vec<_>=Self::search_tx(&tx,s,p,vector,MAX_K,anchor.map(|a|(a.kind.as_str(),a.key.as_str())))?
            .into_iter().map(|h|Identity{kind:h.kind,key:h.key}).collect();
        let l=lexical_tx(&tx,s,p,&expr,anchor,MAX_K)?;
        let g:Vec<_>=match anchor {
            Some(a)=>graph::walk_tx(&tx,s,p,a,depth,MAX_K,include_suggested)?.into_iter().map(|h|h.identity).collect(),
            None=>Vec::new(),
        };
        let ranked=if anchor.is_some(){fuse(&[&v,&l,&g],k)?}else{fuse(&[&v,&l],k)?};
        tx.commit().map_err(err)?;
        Ok(ranked)
    }
}
