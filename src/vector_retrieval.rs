//! Deterministic offline retrieval baseline. Not a learned semantic model.
use crate::{vector_snapshot::{EmbeddingProvider, Profile}, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const MODEL: &str = "atto-ascii-token-hash";
pub const REVISION: &str = "sha256-count-v1";
const MAX_INPUT: usize = 1024 * 1024;

/// ASCII alphanumeric runs, lowercased, hashed into nonnegative count buckets.
/// Fixed byte-level tokenization avoids Unicode-version/platform drift.
/// Non-ASCII text is not supported by this baseline; use a learned provider
/// for multilingual semantic search.
#[derive(Default)]
pub struct LocalHash;

impl EmbeddingProvider for LocalHash {
    fn embed(&mut self, p: &Profile<'_>, input: &[u8]) -> Result<Vec<f32>> {
        if p.model != MODEL || p.revision != REVISION
            || !(1..=4096).contains(&p.dimensions) || input.len() > MAX_INPUT
        {
            return Err("invalid local hash profile or input budget".into());
        }
        let text = std::str::from_utf8(input).map_err(|_| "embedding input must be UTF-8")?;
        let mut counts = vec![0u32; p.dimensions];
        let mut tokens = 0usize;
        for token in text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()) {
            let digest = Sha256::digest(token.to_ascii_lowercase().as_bytes());
            let index = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) as usize % p.dimensions;
            counts[index] += 1;
            tokens += 1;
        }
        if tokens == 0 { return Err("no ASCII tokens for local hash baseline".into()); }
        Ok(counts.into_iter().map(|n| n as f32).collect())
    }
}

/// The caller must scope all channels to the same authorized repository,
/// revision and query. This ranker performs no ACL or provenance validation.
/// Channel lists must contain distinct identities in descending relevance.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
    pub kind: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranked {
    pub identity: Identity,
    pub score: u64,
    /// Number of independent supplied channels containing the identity.
    pub channels: usize,
}

/// Integer reciprocal-rank fusion: sum floor(1_000_000/(60+rank)).
/// No scores are represented as compiler certainty or probabilities.
pub fn fuse(channels: &[&[Identity]], k: usize) -> Result<Vec<Ranked>> {
    if channels.is_empty() || channels.len() > 8 || !(1..=100).contains(&k) {
        return Err("invalid rank fusion budget".into());
    }
    let mut scores = BTreeMap::<Identity,(u64,usize)>::new();
    for channel in channels {
        if channel.len() > 1000 { return Err("rank channel exceeds budget".into()); }
        let mut seen = BTreeSet::new();
        for (i, id) in channel.iter().enumerate() {
            if !matches!(id.kind.as_str(),"concept"|"file"|"symbol"|"commit"|"pr"|"test"|"spec"|"proof"|"repository")
                || id.key.is_empty() || id.key.len() > 1024 || id.key.chars().any(char::is_control)
                || !seen.insert(id)
            {
                return Err("invalid or duplicate rank identity".into());
            }
            let e = scores.entry(id.clone()).or_default();
            e.0 += 1_000_000 / (61 + i as u64);
            e.1 += 1;
        }
    }
    let mut result: Vec<_> = scores.into_iter().map(|(identity,(score,channels))| Ranked {identity,score,channels}).collect();
    result.sort_by(|a,b| b.score.cmp(&a.score).then_with(|| a.identity.cmp(&b.identity)));
    result.truncate(k);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(key: &str) -> Identity { Identity {kind:"symbol".into(),key:key.into()} }
    #[test]
    fn offline_token_counts_and_profile_admission() {
        let p = Profile {model:MODEL,revision:REVISION,template:"raw-v1",dimensions:128};
        let mut provider = LocalHash;
        let a = provider.embed(&p,b"actor_heap actor").unwrap();
        let b = provider.embed(&p,b"ACTOR heap ACTOR").unwrap();
        assert_eq!(a,b);
        assert_eq!(a.iter().sum::<f32>(),3.);
        assert!(provider.embed(&p,b"...").is_err());
        assert!(provider.embed(&p,&[255]).is_err());
        let wrong = Profile {revision:"unknown",..p};
        assert!(provider.embed(&wrong,b"actor").is_err());
    }
    #[test]
    fn rank_fusion_consensus_deterministic_and_bounded() {
        let a = [id("a"),id("b")];
        let b = [id("b"),id("c")];
        let f = fuse(&[&a,&b],3).unwrap();
        assert_eq!(f[0].identity,id("b"));
        assert_eq!(f[0].channels,2);
        assert_eq!(f,fuse(&[&b,&a],3).unwrap());
        assert_eq!(fuse(&[&a,&b],1).unwrap(),f[..1]);
        let dup = [id("a"),id("a")];
        assert!(fuse(&[&dup],1).is_err());
    }
}
