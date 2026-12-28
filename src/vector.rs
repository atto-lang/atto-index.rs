//! Embeddings and vector search over the transactional store.
//!
//! This is an *isolated* derived index: `vectors` rows are keyed by unit and
//! cascade-delete with their unit, and are rebuilt by `ingest`/`update` from
//! the same facts that populate the row tables. The store remains
//! authoritative; deleting every vector row loses only similarity search.
//!
//! The embedding is a deterministic, dependency-free hashed token embedding
//! (unigrams + adjacent bigrams, SHA-256 bucketed, L2-normalized). It is a
//! lexical similarity signal, not a learned semantic model and not evidence
//! of correctness. A learned embedding provider can replace `embed_text`
//! behind the same storage/search contract without touching queries.

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::{err, Result};

pub const DEFAULT_DIM: usize = 64;
pub const MIN_DIM: usize = 8;
pub const MAX_DIM: usize = 1024;
/// Hard cap on a single similarity scan; larger stores must shard by unit.
pub const MAX_VECTORS: usize = 100_000;
pub const MAX_LIMIT: usize = 100;

pub fn validate_dim(dim: usize) -> Result<()> {
    if !(MIN_DIM..=MAX_DIM).contains(&dim) {
        return Err(format!(
            "embedding dimension {dim} outside {MIN_DIM}..={MAX_DIM}"
        ));
    }
    Ok(())
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_ascii_lowercase())
        .collect()
}

/// Deterministic hashed embedding. Empty input yields the zero vector.
pub fn embed_text(text: &str, dim: usize) -> Result<Vec<f32>> {
    validate_dim(dim)?;
    let tokens = tokenize(text);
    let mut vec = vec![0f32; dim];
    let mut add = |feature: &str| {
        let mut h = Sha256::new();
        h.update(b"atto-index:embed:v1\0");
        h.update((feature.len() as u64).to_be_bytes());
        h.update(feature.as_bytes());
        let d: [u8; 32] = h.finalize().into();
        let bucket = u32::from_be_bytes(d[0..4].try_into().unwrap()) as usize % dim;
        let sign = if d[4] & 1 == 0 { 1.0f32 } else { -1.0f32 };
        vec[bucket] += sign;
    };
    for (i, t) in tokens.iter().enumerate() {
        add(t);
        if let Some(next) = tokens.get(i + 1) {
            add(&format!("{t} {next}"));
        }
    }
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    Ok(vec)
}

pub fn encode(embedding: &[f32]) -> Result<Vec<u8>> {
    validate_dim(embedding.len())?;
    if embedding.iter().any(|v| !v.is_finite()) {
        return Err("embedding contains a non-finite value".into());
    }
    let mut out = Vec::with_capacity(embedding.len() * 4);
    for v in embedding {
        out.extend_from_slice(&v.to_le_bytes());
    }
    Ok(out)
}

pub fn decode(bytes: &[u8], dim: usize) -> Result<Vec<f32>> {
    validate_dim(dim)?;
    if bytes.len() != dim * 4 {
        return Err(format!(
            "embedding blob is {} bytes, expected {}",
            bytes.len(),
            dim * 4
        ));
    }
    let mut out = Vec::with_capacity(dim);
    for chunk in bytes.chunks_exact(4) {
        let v = f32::from_le_bytes(chunk.try_into().unwrap());
        if !v.is_finite() {
            return Err("stored embedding contains a non-finite value".into());
        }
        out.push(v);
    }
    Ok(out)
}

/// Cosine similarity; zero-norm or mismatched inputs score 0.0 (never NaN).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// Signature text embedded for a function: stable, source-independent.
pub fn function_signature_text(qname: &str, owner: &str, ret: &str, arity: i64) -> String {
    format!("{qname} {owner} {ret} arity {arity}")
}

/// Insert/replace one function's embedding inside an ingest transaction.
#[allow(clippy::too_many_arguments)]
pub fn upsert_function_embedding(
    tx: &Transaction<'_>,
    unit_id: i64,
    key: &str,
    qname: &str,
    owner: &str,
    ret: &str,
    arity: i64,
    source_sha256: &str,
    generation: i64,
) -> Result<()> {
    let embedding = embed_text(
        &function_signature_text(qname, owner, ret, arity),
        DEFAULT_DIM,
    )?;
    let blob = encode(&embedding)?;
    tx.execute(
        "INSERT INTO vectors(unit_id,key,dim,embedding,source_sha256,generation) VALUES(?1,?2,?3,?4,?5,?6) \
         ON CONFLICT(key) DO UPDATE SET unit_id=excluded.unit_id, dim=excluded.dim, \
         embedding=excluded.embedding, source_sha256=excluded.source_sha256, generation=excluded.generation",
        params![unit_id, key, DEFAULT_DIM, blob, source_sha256, generation],
    )
    .map_err(err)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub key: String,
    pub score: f32,
    pub dim: usize,
}

/// Brute-force top-k cosine scan over the stored vectors. Deterministic:
/// ties break by key. Zero-score hits are omitted.
pub fn search(conn: &Connection, query: &[f32], limit: usize) -> Result<Vec<Hit>> {
    validate_dim(query.len())?;
    if limit == 0 || limit > MAX_LIMIT {
        return Err(format!("limit must be in 1..={MAX_LIMIT}"));
    }
    let mut st = conn
        .prepare("SELECT key, dim, embedding FROM vectors ORDER BY key")
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(err)?;
    let mut hits = Vec::new();
    let mut count = 0usize;
    for row in rows {
        let (key, dim, blob) = row.map_err(err)?;
        count += 1;
        if count > MAX_VECTORS {
            return Err(format!(
                "vector store exceeds scan budget of {MAX_VECTORS} rows"
            ));
        }
        let dim = usize::try_from(dim).map_err(|_| "negative vector dimension".to_string())?;
        if dim != query.len() {
            continue;
        }
        let embedding = decode(&blob, dim)?;
        let score = cosine(query, &embedding);
        if score > 0.0 {
            hits.push(Hit { key, score, dim });
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.key.cmp(&b.key))
    });
    hits.truncate(limit);
    Ok(hits)
}

/// `similar`: embed a free-text query and return the nearest indexed
/// functions, joined to their stored signature metadata.
pub fn similar(conn: &Connection, query_text: &str, limit: usize) -> Result<Value> {
    if query_text.trim().is_empty() {
        return Err("similar: query text must not be empty".into());
    }
    let query = embed_text(query_text, DEFAULT_DIM)?;
    let hits = search(conn, &query, limit)?;
    let mut out = Vec::new();
    for hit in hits {
        let meta: Option<(String, String, String, i64)> = conn
            .query_row(
                "SELECT qname, owner, ret, arity FROM functions WHERE key=?1",
                [&hit.key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?;
        out.push(json!({
            "key": hit.key,
            "score": hit.score,
            "qname": meta.as_ref().map(|m| m.0.clone()),
            "owner": meta.as_ref().map(|m| m.1.clone()),
            "ret": meta.as_ref().map(|m| m.2.clone()),
            "arity": meta.as_ref().map(|m| m.3),
        }));
    }
    Ok(json!({"query": query_text, "dim": DEFAULT_DIM, "results": out, "truncated": false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn embedding_is_deterministic_and_normalized() {
        let a = embed_text("process payable actor", DEFAULT_DIM).unwrap();
        let b = embed_text("process payable actor", DEFAULT_DIM).unwrap();
        assert_eq!(a, b);
        let norm: f32 = a.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);
        assert_eq!(
            embed_text("", DEFAULT_DIM).unwrap(),
            vec![0f32; DEFAULT_DIM]
        );
        assert!(embed_text("x", MIN_DIM - 1).is_err());
        assert!(embed_text("x", MAX_DIM + 1).is_err());
    }

    #[test]
    fn cosine_is_bounded_and_zero_safe() {
        let a = embed_text("actor send", DEFAULT_DIM).unwrap();
        let b = embed_text("actor send", DEFAULT_DIM).unwrap();
        let c = embed_text("unrelated quantum zzz", DEFAULT_DIM).unwrap();
        assert!((cosine(&a, &b) - 1.0).abs() < 1e-5);
        assert!(cosine(&a, &c) < cosine(&a, &b));
        assert_eq!(cosine(&[0.0; 4], &[1.0; 4]), 0.0);
        assert_eq!(cosine(&[f32::NAN; 4], &[1.0; 4]), 0.0);
        assert_eq!(cosine(&[1.0; 3], &[1.0; 4]), 0.0);
    }

    #[test]
    fn encode_decode_roundtrip_and_rejects_bad_blobs() {
        let v = embed_text("payable", DEFAULT_DIM).unwrap();
        assert_eq!(decode(&encode(&v).unwrap(), DEFAULT_DIM).unwrap(), v);
        assert!(decode(&encode(&v).unwrap()[..4], DEFAULT_DIM).is_err());
        assert!(encode(&[f32::INFINITY; DEFAULT_DIM]).is_err());
    }

    #[test]
    fn search_ranks_and_cascades_with_unit() {
        let mut store = Store::open_memory().unwrap();
        let tx = store.conn.transaction().unwrap();
        tx.execute(
            "INSERT INTO units(path,sha256,size,mtime_ns,compiler,compiler_version,schema,outcome,lines,generation) \
             VALUES('a.atto','x',1,0,'c','1','s','accepted',1,1)",
            [],
        ).unwrap();
        let uid = tx.last_insert_rowid();
        upsert_function_embedding(&tx, uid, "a.atto::pay", "pay", "", "bool", 1, "x", 1).unwrap();
        upsert_function_embedding(&tx, uid, "a.atto::refund", "refund", "", "bool", 1, "x", 1)
            .unwrap();
        tx.commit().unwrap();
        let q = embed_text("pay", DEFAULT_DIM).unwrap();
        let hits = search(&store.conn, &q, 10).unwrap();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].key, "a.atto::pay");
        assert!(search(&store.conn, &q, 0).is_err());
        assert!(search(&store.conn, &q, MAX_LIMIT + 1).is_err());
        store.remove_units(&["a.atto".to_string()]).unwrap();
        assert!(search(&store.conn, &q, 10).unwrap().is_empty());
    }
}
