//! Host-only, exact cosine retrieval over explicit Git snapshots.
//! Embeddings are supplied by a caller; this module never contacts a provider.
use crate::{err, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::Path;
use std::collections::{BTreeMap, BTreeSet};
use rusqlite::{OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

pub mod graph;
pub mod lexical;

const MAX_DIM: usize = 4096;
const MAX_ROWS: usize = 10_000;
const MAX_COMPONENTS: usize = 4_000_000;
const MAX_K: usize = 100;
const MAX_KEY: usize = 1024;
const MAX_INPUT: usize = 1024 * 1024;
const MAX_INPUT_TOTAL: usize = 32 * 1024 * 1024;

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

/// An exact canonical input to a caller-selected provider. The key is provenance,
/// not an input to inference: callers must include any desired context in bytes.
pub struct Input<'a> {
    pub kind: &'a str,
    pub key: &'a str,
    pub bytes: &'a [u8],
}

/// Implementations are supplied by the operator. A provider must be pinned to
/// the complete profile (including weights, tokenizer, pooling and template).
/// The library does not instantiate a remote provider or authenticate this claim.
pub trait EmbeddingProvider {
    fn embed(&mut self, profile: &Profile<'_>, input: &[u8]) -> Result<Vec<f32>>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Publication {
    pub entities: usize,
    pub inferred: usize,
    pub reused: usize,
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
CREATE TABLE IF NOT EXISTS vector_cache_v1 (
  repository TEXT NOT NULL, model TEXT NOT NULL, revision TEXT NOT NULL,
  template TEXT NOT NULL, dimensions INTEGER NOT NULL CHECK(dimensions BETWEEN 1 AND 4096),
  input_sha256 TEXT NOT NULL,
  embedding BLOB NOT NULL CHECK(length(embedding)=4*dimensions),
  PRIMARY KEY(repository,model,revision,template,dimensions,input_sha256)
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
        // The independent-reader qualification assumes WAL. Require it for
        // durable databases rather than silently falling back to rollback mode.
        // SQLite's explicit in-memory database cannot use WAL.
        let mode:String=db.query_row("PRAGMA journal_mode=WAL",[],|r|r.get(0)).map_err(err)?;
        if mode!="wal" && !(path==Path::new(":memory:") && mode=="memory") {
            return Err("file-backed vector store requires SQLite WAL".into());
        }
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")
            .map_err(err)?;
        db.execute_batch(SCHEMA).map_err(err)?;
        db.execute_batch(graph::SCHEMA).map_err(err)?;
        Ok(Self { db })
    }

    /// Read-only query connection: never create a database or run migrations.
    pub fn open_readonly(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
        db.busy_timeout(std::time::Duration::from_millis(250)).map_err(err)?;
        db.execute_batch("PRAGMA query_only=ON;").map_err(err)?;
        Ok(Self { db })
    }

    /// Publish an immutable complete supplied snapshot/profile.
    /// Identical retries are no-ops; divergent retries leave the previous publication intact.
    /// A caller must bind the supplied identities and input digest to real Git objects;
    /// this API does not authenticate Git objects, model weights or provider output.
    pub fn publish(&mut self, s: &Scope<'_>, p: &Profile<'_>, entries: &[Entry]) -> Result<()> {
        validate(s, p)?;
        if graph::required(p) { return Err("evidence profile requires atomic graph publication".into()); }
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
        Self::replace(&tx, s, p, entries)?;
        tx.commit().map_err(err)
    }

    fn replace(tx: &Transaction<'_>, s: &Scope<'_>, p: &Profile<'_>, entries: &[Entry]) -> Result<()> {
        // A commit/profile is an immutable inventory. Identical retries are no-ops.
        // Compare the entire inventory, not just the count or a claimed digest.
        let mut expected = BTreeMap::new();
        for e in entries {
            if expected.insert((e.kind.clone(), e.key.clone()), e).is_some() {
                return Err("duplicate vector entity".into());
            }
        }
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM vector_snapshots_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6)",
            params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64],
            |r| r.get(0),
        ).map_err(err)?;
        if exists {
            let mut stmt = tx.prepare("SELECT kind,entity_key,input_sha256,embedding FROM vector_entries_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6 LIMIT ?7").map_err(err)?;
            let mut rows = stmt.query(params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,(entries.len()+1) as i64]).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                let k: String = row.get(0).map_err(err)?;
                let key: String = row.get(1).map_err(err)?;
                let digest: String = row.get(2).map_err(err)?;
                let bytes: Vec<u8> = row.get(3).map_err(err)?;
                let e = expected.remove(&(k,key)).ok_or("conflicting vector snapshot inventory")?;
                if digest != e.input_sha256 || bytes != encode(&e.vector) {
                    return Err("conflicting vector snapshot content".into());
                }
            }
            if !expected.is_empty() {
                return Err("conflicting vector snapshot inventory".into());
            }
            return Ok(());
        }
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
        Ok(())
    }

    /// Derive input digests from actual bytes, reuse provider-derived vectors within
    /// the repository/profile, and publish cache additions and snapshot together.
    /// No provider calls run inside the write transaction. A concurrent cache
    /// insertion with a different vector aborts publication, rather than silently
    /// selecting between incompatible results. Divergent inventories for the same
    /// commit/profile are rejected atomically.
    pub fn publish_inputs(
        &mut self,
        s: &Scope<'_>,
        p: &Profile<'_>,
        inputs: &[Input<'_>],
        provider: &mut impl EmbeddingProvider,
    ) -> Result<Publication> {
        self.publish_inputs_inner(s,p,inputs,provider,None)
    }

    /// Atomically publish provider-derived embeddings, cache and complete graph.
    /// The caller supplies source/edge evidence; this does not certify it.
    pub fn publish_inputs_with_graph(
        &mut self, s:&Scope<'_>, p:&Profile<'_>, inputs:&[Input<'_>],
        provider:&mut impl EmbeddingProvider, nodes:&[graph::Node], edges:&[graph::Edge],
    ) -> Result<Publication> {
        validate(s,p)?;
        graph::check_profile(p,nodes)?;
        graph::check_profile_edges(p,edges)?;
        let raw=graph::canonical(s,nodes,edges)?;
        // Reject mismatched provenance before invoking the provider.
        graph::check_inputs(inputs,nodes)?;
        self.publish_inputs_inner(s,p,inputs,provider,Some((nodes,raw)))
    }

    fn publish_inputs_inner(
        &mut self, s:&Scope<'_>, p:&Profile<'_>, inputs:&[Input<'_>],
        provider:&mut impl EmbeddingProvider, graph_data:Option<(&[graph::Node],String)>,
    ) -> Result<Publication> {
        validate(s, p)?;
        if graph::required(p) && graph_data.is_none() { return Err("evidence profile requires atomic graph publication".into()); }
        if inputs.len() > row_limit(p.dimensions) {
            return Err("vector snapshot exceeds exact-search budget".into());
        }
        let mut seen = BTreeSet::new();
        let mut total = 0usize;
        for input in inputs {
            if !kind(input.kind) || !valid_text(input.key)
                || !seen.insert((input.kind, input.key))
                || input.bytes.len() > MAX_INPUT
            {
                return Err("invalid or duplicate embedding input".into());
            }
            total += input.bytes.len();
            if total > MAX_INPUT_TOTAL {
                return Err("embedding input budget exceeded".into());
            }
        }
        let mut vectors = BTreeMap::<String, Vec<f32>>::new();
        let mut inferred = 0;
        let mut entries = Vec::with_capacity(inputs.len());
        for input in inputs {
            let digest = format!("{:x}", Sha256::digest(input.bytes));
            if let std::collections::btree_map::Entry::Vacant(slot) = vectors.entry(digest.clone()) {
                let cached: Option<Vec<u8>> = self.db.query_row(
                    "SELECT embedding FROM vector_cache_v1 WHERE repository=?1 AND model=?2 AND revision=?3 AND template=?4 AND dimensions=?5 AND input_sha256=?6",
                    params![s.repository,p.model,p.revision,p.template,p.dimensions as i64,digest],
                    |row| row.get(0),
                ).optional().map_err(err)?;
                let vector = match cached {
                    Some(bytes) => decode(&bytes, p.dimensions)?,
                    None => {
                        inferred += 1;
                        provider.embed(p, input.bytes)?
                    }
                };
                norm(&vector, p.dimensions)?;
                slot.insert(vector);
            }
            entries.push(Entry {
                kind: input.kind.into(),
                key: input.key.into(),
                input_sha256: digest.clone(),
                vector: vectors[&digest].clone(),
            });
        }
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        for (digest, vector) in &vectors {
            let bytes = encode(vector);
            tx.execute(
                "INSERT INTO vector_cache_v1 VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT DO NOTHING",
                params![s.repository,p.model,p.revision,p.template,p.dimensions as i64,digest,bytes],
            ).map_err(err)?;
            let actual: Vec<u8> = tx.query_row(
                "SELECT embedding FROM vector_cache_v1 WHERE repository=?1 AND model=?2 AND revision=?3 AND template=?4 AND dimensions=?5 AND input_sha256=?6",
                params![s.repository,p.model,p.revision,p.template,p.dimensions as i64,digest],
                |row| row.get(0),
            ).map_err(err)?;
            if actual != bytes {
                return Err("conflicting cached embedding for pinned input/profile".into());
            }
        }
        Self::replace(&tx, s, p, &entries)?;
        if let Some((nodes,raw))=graph_data { graph::publish_tx(&tx,s,p,nodes,&raw)?; }
        tx.commit().map_err(err)?;
        Ok(Publication { entities: inputs.len(), inferred, reused: inputs.len() - inferred })
    }

    /// Exact reference search. Never mixes models, repositories or Git revisions.
    /// Missing publication is distinct from a published empty snapshot.
    pub fn search(&self, s: &Scope<'_>, p: &Profile<'_>, query: &[f32], k: usize) -> Result<Vec<Hit>> {
        validate(s, p)?;
        if !(1..=MAX_K).contains(&k) {
            return Err("invalid vector result limit".into());
        }
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let hits = Self::search_tx(&tx, s, p, query, k, None)?;
        tx.commit().map_err(err)?;
        Ok(hits)
    }

    /// Similarity is a suggestion, not a compiler-certified edge.
    pub fn related(&self, s: &Scope<'_>, p: &Profile<'_>, entity_kind: &str, key: &str, k: usize) -> Result<Vec<Hit>> {
        validate(s, p)?;
        if !kind(entity_kind) || !valid_text(key) || !(1..=MAX_K).contains(&k) {
            return Err("invalid vector anchor or result limit".into());
        }
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let anchor: Vec<u8> = tx.query_row(
            "SELECT embedding FROM vector_entries_v1 WHERE repository=?1 AND commit_id=?2 AND model=?3 AND revision=?4 AND template=?5 AND dimensions=?6 AND kind=?7 AND entity_key=?8",
            params![s.repository,s.commit,p.model,p.revision,p.template,p.dimensions as i64,entity_kind,key],
            |r| r.get(0),
        ).map_err(err)?;
        let vector = decode(&anchor, p.dimensions)?;
        let hits = Self::search_tx(&tx, s, p, &vector, k, Some((entity_kind,key)))?;
        tx.commit().map_err(err)?;
        Ok(hits)
    }

    fn search_tx(tx: &Transaction<'_>, s: &Scope<'_>, p: &Profile<'_>, query: &[f32], k: usize, exclude: Option<(&str,&str)>) -> Result<Vec<Hit>> {
        let qnorm = norm(query, p.dimensions)?;
        graph::require_receipt(tx,s,p)?;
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
            let mut scanned = 0;
            while let Some(row) = rows.next().map_err(err)? {
                if scanned == limit {
                    return Err("stored vector snapshot exceeds exact-search budget".into());
                }
                scanned += 1;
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
                if exclude != Some((entity_kind.as_str(), key.as_str())) {
                    hits.push(Hit { kind: entity_kind, key, input_sha256, cosine: (dot / (qnorm * vnorm)).clamp(-1.0, 1.0) });
                }
            }
        }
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
        assert!(db.publish(&s,&p,&[]).is_err());
        let empty = Scope { commit: "3333333333333333333333333333333333333333", ..s.clone() };
        db.publish(&empty,&p,&[]).unwrap();
        assert!(db.search(&empty,&p,&[1.,0.],1).unwrap().is_empty());
    }
    #[test]
    fn file_backed_wal_reader_observes_one_snapshot() {
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) { let _=std::fs::remove_dir_all(&self.0); }
        }
        let scratch=Scratch(std::env::temp_dir().join(format!("atto-vector-wal-{}-{}",
            std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
        std::fs::create_dir(&scratch.0).unwrap();
        let path=scratch.0.join("vectors.sqlite");
        let mut writer=VectorStore::open(&path).unwrap();
        let mode:String=writer.db.query_row("PRAGMA journal_mode",[],|r|r.get(0)).unwrap();
        assert_eq!(mode,"wal");
        let sync:i64=writer.db.query_row("PRAGMA synchronous",[],|r|r.get(0)).unwrap();
        assert_eq!(sync,2);
        let s=scope();
        let p=profile();
        writer.publish(&s,&p,&[entry("first",[1.,0.])]).unwrap();
        let reader=VectorStore::open_readonly(&path).unwrap();
        let tx=reader.db.unchecked_transaction().unwrap();
        assert_eq!(VectorStore::search_tx(&tx,&s,&p,&[1.,0.],1,None).unwrap()[0].key,"first");
        let next=Scope{commit:"2222222222222222222222222222222222222222",..s.clone()};
        writer.publish(&next,&p,&[entry("second",[1.,0.])]).unwrap();
        assert!(VectorStore::search_tx(&tx,&next,&p,&[1.,0.],1,None).is_err());
        assert_eq!(VectorStore::search_tx(&tx,&s,&p,&[1.,0.],1,None).unwrap()[0].key,"first");
        tx.commit().unwrap();
        assert_eq!(reader.search(&next,&p,&[1.,0.],1).unwrap()[0].key,"second");
        assert!(reader.db.execute("DELETE FROM vector_snapshots_v1",[]).is_err());
        drop(reader);
        drop(writer);
        let reopened=VectorStore::open_readonly(&path).unwrap();
        assert_eq!(reopened.search(&next,&p,&[1.,0.],1).unwrap()[0].key,"second");
    }

    struct CountingProvider { calls: usize, fail: bool }
    impl EmbeddingProvider for CountingProvider {
        fn embed(&mut self, _: &Profile<'_>, bytes: &[u8]) -> Result<Vec<f32>> {
            self.calls += 1;
            if self.fail { return Err("inference failed".into()); }
            Ok(if bytes == b"first" { vec![1.,0.] } else { vec![0.,1.] })
        }
    }

    #[test]
    fn content_reuse_rename_history_and_model_change() {
        let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
        let s = scope();
        let p = profile();
        let mut provider = CountingProvider { calls: 0, fail: false };
        let first = [
            Input { kind: "file", key: "a", bytes: b"first" },
            Input { kind: "concept", key: "same", bytes: b"first" },
        ];
        assert_eq!(db.publish_inputs(&s,&p,&first,&mut provider).unwrap(),
            Publication { entities: 2, inferred: 1, reused: 1 });
        let next = Scope { commit: "2222222222222222222222222222222222222222", ..s.clone() };
        let changed = [
            Input { kind: "file", key: "renamed", bytes: b"first" },
            Input { kind: "commit", key: "change", bytes: b"second" },
        ];
        assert_eq!(db.publish_inputs(&next,&p,&changed,&mut provider).unwrap(),
            Publication { entities: 2, inferred: 1, reused: 1 });
        assert_eq!(provider.calls,2);
        assert_eq!(db.search(&next,&p,&[1.,0.],1).unwrap()[0].key,"renamed");
        assert_eq!(db.search(&s,&p,&[1.,0.],2).unwrap().len(),2);
        let other = Profile { revision: "weights-v2", ..p.clone() };
        assert_eq!(db.publish_inputs(&next,&other,&changed,&mut provider).unwrap().inferred,2);
        let other_repo = Scope { repository: "other", ..next.clone() };
        assert_eq!(db.publish_inputs(&other_repo,&p,&changed,&mut provider).unwrap().inferred,2);
        assert_eq!(provider.calls,6);
    }

    #[test]
    fn failed_inference_and_duplicate_inputs_do_not_replace_snapshot() {
        let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
        let s = scope();
        let p = profile();
        let mut provider = CountingProvider { calls: 0, fail: false };
        db.publish_inputs(&s,&p,&[Input {kind:"file",key:"old",bytes:b"first"}],&mut provider).unwrap();
        provider.fail = true;
        assert!(db.publish_inputs(&s,&p,&[Input {kind:"file",key:"new",bytes:b"second"}],&mut provider).is_err());
        assert_eq!(db.search(&s,&p,&[1.,0.],1).unwrap()[0].key,"old");
        let count = provider.calls;
        assert!(db.publish_inputs(&s,&p,&[
            Input {kind:"file",key:"duplicate",bytes:b"a"},
            Input {kind:"file",key:"duplicate",bytes:b"b"},
        ],&mut provider).is_err());
        assert_eq!(provider.calls,count);
        provider.fail = false;
        let input = [Input {kind:"file",key:"new",bytes:b"second"}];
        assert!(db.publish_inputs(&s,&p,&input,&mut provider).is_err());
        let next = Scope { commit: "2222222222222222222222222222222222222222", ..s.clone() };
        // The failed publication must not leave a cache entry behind.
        assert_eq!(db.publish_inputs(&next,&p,&input,&mut provider).unwrap().inferred,1);
        assert_eq!(db.search(&next,&p,&[0.,1.],1).unwrap()[0].key,"new");
    }

    #[test]
    fn immutable_inventory_is_order_independent_and_noop() {
        let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
        let s = scope();
        let p = profile();
        let a = entry("a",[1.,0.]);
        let b = entry("b",[0.,1.]);
        db.publish(&s,&p,&[a.clone(),b.clone()]).unwrap();
        let before: i64 = db.db.query_row("SELECT total_changes()", [], |r| r.get(0)).unwrap();
        db.publish(&s,&p,&[b,a.clone()]).unwrap();
        let after: i64 = db.db.query_row("SELECT total_changes()", [], |r| r.get(0)).unwrap();
        assert_eq!(after,before);
        assert!(db.publish(&s,&p,&[a.clone()]).is_err());
        assert!(db.publish(&s,&p,&[a.clone(),a]).is_err());
        assert_eq!(db.search(&s,&p,&[1.,0.],2).unwrap().len(),2);
    }

    #[test]
    fn related_crosses_entity_kinds_without_self_or_revision_leaks() {
        let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
        let s = scope();
        let p = profile();
        let mut concept = entry("ownership", [1.,0.]);
        concept.kind = "concept".into();
        let mut commit = entry("change", [1.,1.]);
        commit.kind = "commit".into();
        db.publish(&s,&p,&[concept,entry("heap.atto",[1.,0.]),commit]).unwrap();
        let hits = db.related(&s,&p,"concept","ownership",2).unwrap();
        assert_eq!(hits.iter().map(|h| h.kind.as_str()).collect::<Vec<_>>(),vec!["file","commit"]);
        assert!(db.related(&s,&p,"concept","missing",2).is_err());
        let other = Scope { commit:"2222222222222222222222222222222222222222",..s.clone() };
        assert!(db.related(&other,&p,"concept","ownership",2).is_err());
    }

}
