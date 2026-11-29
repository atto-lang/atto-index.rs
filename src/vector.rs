//! Host-only, exact cosine retrieval over explicit Git snapshots.
//! Embeddings are supplied by a caller; this module never contacts a provider.
use crate::{err, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::Path;

const MAX_DIM: usize = 4096;
const MAX_ROWS: usize = 10_000;
const MAX_COMPONENTS: usize = 4_000_000;
const MAX_K: usize = 100;
const MAX_KEY: usize = 1024;

#[derive(Clone, Debug)]
pub struct Scope<'a> {
    pub repository: &'a str,
    pub commit: &'a str,
}

#[derive(Clone, Debug)]
pub struct Profile<'a> {
    pub model: &'a str,
    pub revision: &'a str,
    pub template: &'a str,
    pub dimensions: usize,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: String,
    pub key: String,
    pub input_sha256: String,
    pub vector: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: String,
    pub key: String,
    pub input_sha256: String,
    pub cosine: f64,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS vector_snapshots_v1 (
  repository TEXT NOT NULL, commit_id TEXT NOT NULL,
  model TEXT NOT NULL, revision TEXT NOT NULL, template TEXT NOT NULL,
  dimensions INTEGER NOT NULL CHECK(dimensions BETWEEN 1 AND 4096),
  PRIMARY KEY(repository,commit_id,model,revision,template,dimensions)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS vector_entries_v1 (
  repository TEXT NOT NULL, commit_id TEXT NOT NULL,
  model TEXT NOT NULL, revision TEXT NOT NULL, template TEXT NOT NULL,
  dimensions INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('concept','file','symbol','commit','pr','test','spec','proof','repository')),
  entity_key TEXT NOT NULL, input_sha256 TEXT NOT NULL,
  embedding BLOB NOT NULL CHECK(length(embedding)=4*dimensions),
  PRIMARY KEY(repository,commit_id,model,revision,template,dimensions,kind,entity_key),
  FOREIGN KEY(repository,commit_id,model,revision,template,dimensions)
    REFERENCES vector_snapshots_v1 ON DELETE CASCADE
) WITHOUT ROWID;
";

pub struct VectorStore {
    db: Connection,
}

fn valid_text(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_KEY && !s.chars().any(char::is_control)
}

fn hex(s: &str, size: usize) -> bool {
    s.len() == size && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn kind(s: &str) -> bool {
    matches!(s, "concept" | "file" | "symbol" | "commit" | "pr" | "test" | "spec" | "proof" | "repository")
}

fn validate(scope: &Scope<'_>, p: &Profile<'_>) -> Result<()> {
    if !valid_text(scope.repository)
        || !(hex(scope.commit, 40) || hex(scope.commit, 64))
        || !valid_text(p.model)
        || !valid_text(p.revision)
        || !valid_text(p.template)
        || !(1..=MAX_DIM).contains(&p.dimensions)
    {
        return Err("invalid vector scope or profile".into());
    }
    Ok(())
}

fn norm(v: &[f32], dimensions: usize) -> Result<f64> {
    if v.len() != dimensions || v.iter().any(|x| !x.is_finite()) {
        return Err("invalid embedding dimensions or components".into());
    }
    let squared: f64 = v.iter().map(|&x| f64::from(x).powi(2)).sum();
    if squared == 0.0 {
        return Err("zero embedding".into());
    }
    Ok(squared.sqrt())
}

fn encode(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn decode(bytes: &[u8], dimensions: usize) -> Result<Vec<f32>> {
    if bytes.len() != dimensions * 4 {
        return Err("invalid stored embedding length".into());
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

fn row_limit(dimensions: usize) -> usize {
    MAX_ROWS.min(MAX_COMPONENTS / dimensions)
}

impl VectorStore {
    /// Use a dedicated operator-selected vector database, not static.sqlite.
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path).map_err(err)?;
        db.busy_timeout(std::time::Duration::from_millis(250)).map_err(err)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")
            .map_err(err)?;
        db.execute_batch(SCHEMA).map_err(err)?;
        Ok(Self { db })
    }

    /// Atomically replace the complete supplied snapshot/profile.
    /// A duplicate entity or malformed vector leaves the previous publication intact.
    /// A caller must bind the supplied identities and input digest to real Git objects;
    /// this API does not authenticate Git objects, model weights or provider output.
    pub fn publish(&mut self, s: &Scope<'_>, p: &Profile<'_>, entries: &[Entry]) -> Result<()> {
        validate(s, p)?;
        if entries.len() > row_limit(p.dimensions) {
            return Err("vector snapshot exceeds exact-search budget".into());
        }
        for e in entries {
            if !kind(&e.kind) || !valid_text(&e.key) || !hex(&e.input_sha256, 64) {
                return Err("invalid vector entity identity".into());
            }
            norm(&e.vector, p.dimensions)?;
        }
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        tx.execute(
            "DELETE FROM vector_snapshots_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6",
            params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],
        ).map_err(err)?;
        tx.execute(
            "INSERT INTO vector_snapshots_v1 VALUES (?1,?2,?3,?4,?5,?6)",
            params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],
        ).map_err(err)?;
        {
            let mut insert = tx.prepare("INSERT INTO vector_entries_v1 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)").map_err(err)?;
            for e in entries {
                insert.execute(params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,e.kind,e.key,e.input_sha256,encode(&e.vector)]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }

    /// Exact reference search. Never mixes models, repositories or Git revisions.
    /// Missing publication is distinct from a published empty snapshot.
    pub fn search(&self, s: &Scope<'_>, p: &Profile<'_>, query: &[f32], k: usize) -> Result<Vec<Hit>> {
        validate(s, p)?;
        if !(1..=MAX_K).contains(&k) {
            return Err("invalid vector result limit".into());
        }
        let qnorm = norm(query, p.dimensions)?;
        // One read transaction pins presence and all rows to the same SQLite snapshot.
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM vector_snapshots_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6)",
            params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],
            |r| r.get(0),
        ).map_err(err)?;
        if !exists {
            return Err("vector snapshot/profile missing".into());
        }
        let mut hits = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT kind,entity_key,input_sha256,embedding FROM vector_entries_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6 LIMIT ?7").map_err(err)?;
            let limit = row_limit(p.dimensions);
            let mut rows = stmt.query(params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,(limit+1) as i64]).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                if hits.len() == limit {
                    return Err("stored vector snapshot exceeds exact-search budget".into());
                }
                let entity_kind: String = row.get(0).map_err(err)?;
                let key: String = row.get(1).map_err(err)?;
                let input_sha256: String = row.get(2).map_err(err)?;
                if !kind(&entity_kind) || !valid_text(&key) || !hex(&input_sha256, 64) {
                    return Err("invalid stored vector identity".into());
                }
                let bytes = row.get::<_, Vec<u8>>(3).map_err(err)?;
                let v = decode(&bytes, p.dimensions)?;
                let vnorm = norm(&v, p.dimensions)?;
                let dot: f64 = query.iter().zip(&v).map(|(&a,&b)| f64::from(a)*f64::from(b)).sum();
                hits.push(Hit { kind: entity_kind, key, input_sha256, cosine: (dot / (qnorm * vnorm)).clamp(-1.0, 1.0) });
            }
        }
        tx.commit().map_err(err)?;
        hits.sort_by(|a,b| b.cosine.total_cmp(&a.cosine).then_with(|| a.kind.cmp(&b.kind)).then_with(|| a.key.cmp(&b.key)));
        hits.truncate(k);
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope() -> Scope<'static> {
        Scope { repository: "github.com/atto-lang/example", commit: "1111111111111111111111111111111111111111" }
    }
    fn profile() -> Profile<'static> {
        Profile { model: "test", revision: "weights-v1", template: "input-v1", dimensions: 2 }
    }
    fn entry(key: &str, v: [f32; 2]) -> Entry {
        Entry { kind: "file".into(), key: key.into(), input_sha256: "a".repeat(64), vector: v.to_vec() }
    }
    #[test]
    fn exact_rank_ties_and_profile_isolation() {
        let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
        let s = scope();
        let p = profile();
        db.publish(&s, &p, &[entry("z",[1.,0.]),entry("a",[2.,0.]),entry("opposite",[-1.,0.])]).unwrap();
        let hits = db.search(&s,&p,&[1.,0.],3).unwrap();
        assert_eq!(hits.iter().map(|h| h.key.as_str()).collect::<Vec<_>>(), vec!["a","z","opposite"]);
        assert_eq!(hits[0].cosine,1.0);
        assert_eq!(hits[2].cosine,-1.0);
        let other = Profile { revision: "weights-v2", ..p.clone() };
        assert!(db.search(&s,&other,&[1.,0.],3).is_err());
        let other_scope = Scope { repository: "other", ..s.clone() };
        assert!(db.search(&other_scope,&p,&[1.,0.],3).is_err());
    }
    #[test]
    fn invalid_replacement_rolls_back_and_empty_is_explicit() {
        let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
        let s = scope();
        let p = profile();
        db.publish(&s,&p,&[entry("original",[1.,0.])]).unwrap();
        assert!(db.publish(&s,&p,&[entry("duplicate",[1.,0.]),entry("duplicate",[0.,1.])]).is_err());
        assert!(db.publish(&s,&p,&[entry("bad",[f32::NAN,1.])]).is_err());
        assert!(db.publish(&s,&p,&[entry("zero",[0.,0.])]).is_err());
        assert!(db.search(&s,&p,&[0.,0.],1).is_err());
        assert_eq!(db.search(&s,&p,&[1.,0.],1).unwrap()[0].key,"original");
        db.publish(&s,&p,&[]).unwrap();
        assert!(db.search(&s,&p,&[1.,0.],1).unwrap().is_empty());
    }
}
