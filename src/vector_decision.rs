//! Bridge existing typed vector identities into the decision-provider boundary.
//! Caller supplies authorized snapshot-bound retrieval and payloads. No fetch,
//! network transport, proof promotion or implicit candidate truncation.
use crate::decision_provider::{evaluate_local, payload_digest, DecisionProvider, Item, ProviderError, MAX_BATCH, MAX_PAYLOAD, MAX_TOTAL};
use crate::hybrid_rank::{Candidate, Digest, Ranked, Scope};
use crate::vector_retrieval::Identity;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub struct Channel<'a> {
    pub workspace: Digest,
    pub snapshot: Digest,
    pub predicate: Digest,
    /// Descending relevance, with no duplicate typed identities.
    pub identities: &'a [Identity],
}

pub struct Payload<'a> {
    pub identity: &'a Identity,
    pub workspace: Digest,
    pub snapshot: Digest,
    /// Expected content digest from the authorized snapshot.
    pub input: Digest,
    pub bytes: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
    pub identity: Identity,
    pub ranked: Ranked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeError {
    Budget,
    Scope,
    Identity,
    Duplicate,
    Payload,
    Provider(ProviderError),
}

// Existing vector kinds contain no colon. This encoding is injective even
// when keys contain colons. Keep the complete key within the rank API limit.
fn key(id: &Identity) -> Result<String, BridgeError> {
    if !matches!(id.kind.as_str(), "concept" | "file" | "symbol" | "commit" | "pr" | "test" | "spec" | "proof" | "repository")
        || id.key.is_empty()
        || id.key.len() > 1024 - id.kind.len() - 1
        || id.key.chars().any(char::is_control)
    {
        return Err(BridgeError::Identity);
    }
    Ok(format!("{}:{}", id.kind, id.key))
}

/// Evaluate an explicit shortlist, using one rank per lexical/vector/ontology
/// channel. Union size must fit the provider's bound; an oversized union is
/// rejected, never silently reduced. Payloads must cover exactly that union.
/// Scope equality is not authentication; caller must establish authorization
/// and bind the channel results and expected input digests to the snapshot.
pub fn rerank_shortlist(
    provider: &mut impl DecisionProvider,
    scope: &Scope,
    predicate: &str,
    channels: [Option<Channel<'_>>; 3],
    payloads: &[Payload<'_>],
    limit: usize,
) -> Result<Vec<Hit>, BridgeError> {
    if payloads.is_empty() || payloads.len() > MAX_BATCH {
        return Err(BridgeError::Budget);
    }
    let mut ranks = BTreeMap::<Identity, [Option<u16>; 3]>::new();
    for (lane, channel) in channels.into_iter().enumerate() {
        let Some(channel) = channel else { continue };
        if channel.workspace != scope.workspace || channel.snapshot != scope.snapshot || channel.predicate != scope.predicate {
            return Err(BridgeError::Scope);
        }
        if channel.identities.len() > MAX_BATCH {
            return Err(BridgeError::Budget);
        }
        for (i, id) in channel.identities.iter().enumerate() {
            key(id)?;
            let row = ranks.entry(id.clone()).or_default();
            if row[lane].replace((i + 1) as u16).is_some() {
                return Err(BridgeError::Duplicate);
            }
            if ranks.len() > MAX_BATCH {
                return Err(BridgeError::Budget);
            }
        }
    }
    if ranks.len() != payloads.len() {
        return Err(BridgeError::Payload);
    }
    let mut seen = BTreeSet::new();
    let mut total = predicate.len();
    let mut identities = BTreeMap::new();
    let mut items = Vec::with_capacity(payloads.len());
    for p in payloads {
        if p.workspace != scope.workspace || p.snapshot != scope.snapshot {
            return Err(BridgeError::Scope);
        }
        if !seen.insert(p.identity) {
            return Err(BridgeError::Duplicate);
        }
        let row = ranks.get(p.identity).ok_or(BridgeError::Payload)?;
        total = total.checked_add(p.bytes.len()).ok_or(BridgeError::Budget)?;
        if p.bytes.len() > MAX_PAYLOAD || total > MAX_TOTAL {
            return Err(BridgeError::Budget);
        }
        if payload_digest(p.bytes) != p.input {
            return Err(BridgeError::Payload);
        }
        let encoded = key(p.identity)?;
        identities.insert(encoded.clone(), p.identity.clone());
        items.push(Item {
            candidate: Candidate {
                key: encoded,
                workspace: scope.workspace,
                snapshot: scope.snapshot,
                input: p.input,
                lexical_rank: row[0],
                vector_rank: row[1],
                ontology_rank: row[2],
                decision: None,
            },
            payload: p.bytes,
        });
    }
    let ranked = evaluate_local(provider, scope, predicate, &items, limit).map_err(BridgeError::Provider)?;
    ranked.into_iter().map(|ranked| {
        let identity = identities.remove(&ranked.candidate.key).ok_or(BridgeError::Identity)?;
        Ok(Hit { identity, ranked })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision_provider::{predicate_digest, LiteralProvider, Request};
    use crate::hybrid_rank::Receipt;

    fn id(kind: &str, key: &str) -> Identity {
        Identity { kind: kind.into(), key: key.into() }
    }
    fn scope() -> Scope {
        Scope { workspace: [1;32], snapshot: [2;32], predicate: predicate_digest("actor"), provider_profile: LiteralProvider.profile() }
    }
    fn lane(ids: &[Identity]) -> Channel<'_> {
        let s = scope();
        Channel { workspace:s.workspace, snapshot:s.snapshot, predicate:s.predicate, identities:ids }
    }
    fn payload<'a>(id: &'a Identity, bytes: &'a [u8]) -> Payload<'a> {
        let s=scope();
        Payload { identity:id, workspace:s.workspace, snapshot:s.snapshot, input:payload_digest(bytes), bytes }
    }
    struct Spy(usize);
    impl DecisionProvider for Spy {
        fn profile(&self) -> Digest { LiteralProvider.profile() }
        fn evaluate(&mut self, r:&Request<'_>) -> Result<Vec<Receipt>,ProviderError> {
            self.0+=1;
            LiteralProvider.evaluate(r)
        }
    }

    #[test]
    fn typed_identities_fuse_and_rerank_without_collision() {
        let a=id("file","shared:name");
        let b=id("symbol","shared:name");
        let lexical=[a.clone(),b.clone()];
        let vector=[b.clone()];
        let ontology=[a.clone()];
        let p=[payload(&a,b"other"),payload(&b,b"actor")];
        let mut spy=Spy(0);
        let hits=rerank_shortlist(&mut spy,&scope(),"actor",[Some(lane(&lexical)),Some(lane(&vector)),Some(lane(&ontology))],&p,2).unwrap();
        assert_eq!(spy.0,1);
        assert_eq!(hits[0].identity,b);
        assert_eq!(hits[0].ranked.candidate.vector_rank,Some(1));
        assert_eq!(hits[1].identity,a);
        assert_eq!(hits[1].ranked.candidate.ontology_rank,Some(1));
    }
    #[test]
    fn rejects_foreign_lanes_missing_payloads_and_replay_before_provider() {
        let a=id("symbol","a"); let b=id("symbol","b");
        let ids=[a.clone(),b.clone()];
        let mut wrong=lane(&ids); wrong.snapshot[0]^=1;
        let mut spy=Spy(0);
        let p=[payload(&a,b"actor"),payload(&b,b"other")];
        assert_eq!(rerank_shortlist(&mut spy,&scope(),"actor",[Some(wrong),None,None],&p,1),Err(BridgeError::Scope));
        assert_eq!(rerank_shortlist(&mut spy,&scope(),"actor",[Some(lane(&ids)),None,None],&p[..1],1),Err(BridgeError::Payload));
        let mut p=[payload(&a,b"actor"),payload(&b,b"other")];
        p[1].input=p[0].input;
        assert_eq!(rerank_shortlist(&mut spy,&scope(),"actor",[Some(lane(&ids)),None,None],&p,1),Err(BridgeError::Payload));
        assert_eq!(spy.0,0);
    }
    #[test]
    fn rejects_duplicates_and_oversized_union() {
        let a=id("symbol","a"); let ids=[a.clone(),a.clone()];
        let p=[payload(&a,b"actor")]; let mut spy=Spy(0);
        assert_eq!(rerank_shortlist(&mut spy,&scope(),"actor",[Some(lane(&ids)),None,None],&p,1),Err(BridgeError::Duplicate));
        let left:Vec<_>=(0..64).map(|n|id("file",&n.to_string())).collect();
        let right=[id("symbol","extra")];
        assert_eq!(rerank_shortlist(&mut spy,&scope(),"actor",[Some(lane(&left)),Some(lane(&right)),None],&p,1),Err(BridgeError::Budget));
        assert_eq!(spy.0,0);
    }
    #[test]
    fn invalid_identity_boundaries() {
        assert!(key(&id("symbol:bad","x")).is_err());
        assert!(key(&id("file","a\n")).is_err());
        assert!(key(&id("file",&"x".repeat(1020))).is_err());
        assert_ne!(key(&id("file","symbol:x")),key(&id("symbol","file:x")));
    }
}
