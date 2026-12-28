//! JEV-style hybrid decision ranking (host-only reference).
//!
//! Retrieval signals (lexical, vector, ontology ranks) are fused with
//! reciprocal-rank fusion in fixed-point integer units. A caller-selected,
//! trusted local provider may then rerank with *judgments* (scores or
//! abstentions) bound to the exact predicate, payload bytes, workspace and
//! snapshot. Scores are retrieval signals, never facts, proofs or authority.
//! No network, credentials, persistence or fact writes happen here; the
//! provider trait is an integration boundary, not a sandbox.
//!
//! Abstention is a distinct state from a zero score. Reranking is opt-in.
//! Digest equality binds inputs; it does not authenticate the issuer.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest as _, Sha256};

pub type Digest = [u8; 32];

pub const MAX_CANDIDATES: usize = 4096;
pub const MAX_RESULTS: usize = 100;
pub const MAX_BATCH: usize = 64;
pub const MAX_PREDICATE: usize = 8192;
pub const MAX_PAYLOAD: usize = 65536;
pub const MAX_TOTAL: usize = 1024 * 1024;
/// Reciprocal-rank constant (standard RRF k=60), scaled by 1_000_000.
const RRF_K: u64 = 60;
const RRF_SCALE: u64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// Caller-authorized workspace identity (not an authentication token).
    pub workspace: Digest,
    pub snapshot: Digest,
    pub predicate: Digest,
    pub provider_profile: Digest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Provider-reported score in basis points (0..=10000). Not a calibrated
    /// probability and not evidence of correctness.
    ScoreBps(u16),
    /// The provider declined to judge. Distinct from `ScoreBps(0)`.
    Abstain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub scope: Scope,
    pub key: String,
    pub input: Digest,
    pub decision: Decision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub key: String,
    pub workspace: Digest,
    pub snapshot: Digest,
    pub input: Digest,
    pub lexical_rank: Option<u16>,
    pub vector_rank: Option<u16>,
    pub ontology_rank: Option<u16>,
    pub decision: Option<Receipt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranked {
    pub candidate: Candidate,
    pub retrieval_score: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankError {
    Budget,
    InvalidCandidate,
    DuplicateKey,
    ScopeMismatch,
    InvalidRank,
    InvalidDecision,
}

fn contribution(rank: Option<u16>) -> Result<u64, RankError> {
    match rank {
        None => Ok(0),
        Some(r) if r > 0 && usize::from(r) <= MAX_CANDIDATES => {
            Ok(RRF_SCALE / (RRF_K + u64::from(r)))
        }
        Some(_) => Err(RankError::InvalidRank),
    }
}

fn decision_score(candidate: &Candidate) -> Option<u16> {
    match candidate.decision.as_ref().map(|r| &r.decision) {
        Some(Decision::ScoreBps(s)) => Some(*s),
        _ => None,
    }
}

/// Validate the whole batch before returning any result. When
/// `rerank_by_decision` is set, scored candidates precede unscored/abstaining
/// ones (by decision score, then retrieval score); otherwise decisions are
/// carried through untouched and retrieval order decides.
pub fn rank(
    scope: &Scope,
    candidates: Vec<Candidate>,
    limit: usize,
    rerank_by_decision: bool,
) -> Result<Vec<Ranked>, RankError> {
    if candidates.len() > MAX_CANDIDATES || limit == 0 || limit > MAX_RESULTS {
        return Err(RankError::Budget);
    }
    let mut keys = BTreeSet::new();
    let mut results = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if candidate.key.is_empty() || candidate.key.len() > 1024 {
            return Err(RankError::InvalidCandidate);
        }
        if !keys.insert(candidate.key.clone()) {
            return Err(RankError::DuplicateKey);
        }
        if candidate.workspace != scope.workspace || candidate.snapshot != scope.snapshot {
            return Err(RankError::ScopeMismatch);
        }
        if let Some(receipt) = &candidate.decision {
            if receipt.scope != *scope
                || receipt.key != candidate.key
                || receipt.input != candidate.input
            {
                return Err(RankError::ScopeMismatch);
            }
            if matches!(receipt.decision, Decision::ScoreBps(s) if s > 10_000) {
                return Err(RankError::InvalidDecision);
            }
        }
        let retrieval_score = contribution(candidate.lexical_rank)?
            + contribution(candidate.vector_rank)?
            + contribution(candidate.ontology_rank)?;
        if retrieval_score == 0 {
            return Err(RankError::InvalidCandidate);
        }
        results.push(Ranked {
            candidate,
            retrieval_score,
        });
    }
    results.sort_by(|a, b| {
        let decisions = if rerank_by_decision {
            decision_score(&b.candidate).cmp(&decision_score(&a.candidate))
        } else {
            std::cmp::Ordering::Equal
        };
        decisions
            .then_with(|| b.retrieval_score.cmp(&a.retrieval_score))
            .then_with(|| a.candidate.key.cmp(&b.candidate.key))
    });
    results.truncate(limit);
    Ok(results)
}

// ---------------------------------------------------------------------------
// Provider boundary
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderError {
    Budget,
    Scope,
    Input,
    Response,
    Rank(RankError),
    Unavailable,
}

/// A trusted host chooses the provider and scope; a model cannot supply them.
/// Implementations are trusted code. Do not attach a remote transport without
/// a separate outbound-data authorization boundary.
pub trait DecisionProvider {
    fn profile(&self) -> Digest;
    fn evaluate(&mut self, request: &Request<'_>) -> Result<Vec<Receipt>, ProviderError>;
}

pub struct Item<'a> {
    pub candidate: Candidate,
    pub payload: &'a [u8],
}

pub struct Request<'a> {
    pub scope: &'a Scope,
    pub predicate: &'a str,
    pub items: &'a [Item<'a>],
}

fn digest(domain: &[u8], bytes: &[u8]) -> Digest {
    let mut h = Sha256::new();
    h.update(domain);
    h.update((bytes.len() as u64).to_be_bytes());
    h.update(bytes);
    h.finalize().into()
}

pub fn predicate_digest(predicate: &str) -> Digest {
    digest(b"atto-index:jev:predicate:v1\0", predicate.as_bytes())
}

pub fn payload_digest(payload: &[u8]) -> Digest {
    digest(b"atto-index:jev:decision-input:v1\0", payload)
}

/// Offline-only entry point. All input bytes are validated before the
/// provider is invoked, and the complete response is validated before any
/// ranking is returned. No partial publication, silent fallback or fact
/// writes.
pub fn evaluate_local(
    provider: &mut impl DecisionProvider,
    scope: &Scope,
    predicate: &str,
    items: &[Item<'_>],
    limit: usize,
) -> Result<Vec<Ranked>, ProviderError> {
    if items.is_empty()
        || items.len() > MAX_BATCH
        || predicate.is_empty()
        || predicate.len() > MAX_PREDICATE
    {
        return Err(ProviderError::Budget);
    }
    if provider.profile() != scope.provider_profile
        || predicate_digest(predicate) != scope.predicate
    {
        return Err(ProviderError::Scope);
    }
    let mut total = predicate.len();
    let mut keys = BTreeSet::new();
    for item in items {
        total = total
            .checked_add(item.payload.len())
            .ok_or(ProviderError::Budget)?;
        if item.payload.len() > MAX_PAYLOAD || total > MAX_TOTAL {
            return Err(ProviderError::Budget);
        }
        if item.candidate.decision.is_some()
            || !keys.insert(item.candidate.key.as_str())
            || payload_digest(item.payload) != item.candidate.input
        {
            return Err(ProviderError::Input);
        }
    }
    // Validate even candidates that would fall below top-k before provider I/O.
    let candidates: Vec<_> = items.iter().map(|i| i.candidate.clone()).collect();
    rank(scope, candidates.clone(), limit, false).map_err(ProviderError::Rank)?;
    let response = provider.evaluate(&Request {
        scope,
        predicate,
        items,
    })?;
    if response.len() != items.len() {
        return Err(ProviderError::Response);
    }
    let mut by_key = BTreeMap::new();
    for receipt in response {
        if !keys.contains(receipt.key.as_str())
            || receipt.scope != *scope
            || matches!(receipt.decision, Decision::ScoreBps(s) if s > 10_000)
        {
            return Err(ProviderError::Response);
        }
        if by_key.insert(receipt.key.clone(), receipt).is_some() {
            return Err(ProviderError::Response);
        }
    }
    let mut scored = candidates;
    for candidate in &mut scored {
        let receipt = by_key
            .remove(&candidate.key)
            .ok_or(ProviderError::Response)?;
        if receipt.input != candidate.input {
            return Err(ProviderError::Response);
        }
        candidate.decision = Some(receipt);
    }
    rank(scope, scored, limit, true).map_err(ProviderError::Rank)
}

/// Deterministic local lexical baseline for qualification only — not Jev and
/// not a learned model. Exact UTF-8 substring match; invalid UTF-8 abstains.
pub struct LiteralProvider;

impl DecisionProvider for LiteralProvider {
    fn profile(&self) -> Digest {
        digest(b"atto-index:jev:provider:v1\0", b"literal-substring-v1")
    }

    fn evaluate(&mut self, request: &Request<'_>) -> Result<Vec<Receipt>, ProviderError> {
        Ok(request
            .items
            .iter()
            .map(|item| {
                let decision = match std::str::from_utf8(item.payload) {
                    Ok(text) if text.contains(request.predicate) => Decision::ScoreBps(10_000),
                    Ok(_) => Decision::ScoreBps(0),
                    Err(_) => Decision::Abstain,
                };
                Receipt {
                    scope: request.scope.clone(),
                    key: item.candidate.key.clone(),
                    input: item.candidate.input,
                    decision,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            workspace: [5; 32],
            snapshot: [1; 32],
            predicate: [2; 32],
            provider_profile: [3; 32],
        }
    }

    fn candidate(key: &str, rank: u16) -> Candidate {
        Candidate {
            key: key.into(),
            workspace: scope().workspace,
            snapshot: scope().snapshot,
            input: [4; 32],
            lexical_rank: Some(rank),
            vector_rank: None,
            ontology_rank: None,
            decision: None,
        }
    }

    fn receipt(key: &str, decision: Decision) -> Receipt {
        Receipt {
            scope: scope(),
            key: key.into(),
            input: [4; 32],
            decision,
        }
    }

    #[test]
    fn signals_fuse_without_decision() {
        let a = candidate("a", 1);
        let mut b = candidate("b", 2);
        b.vector_rank = Some(2);
        b.ontology_rank = Some(3);
        let ranked = rank(&scope(), vec![a, b], 2, false).unwrap();
        assert_eq!(ranked[0].candidate.key, "b");
        assert_eq!(ranked[0].candidate.decision, None);
    }

    #[test]
    fn bounded_permutation_oracle() {
        for a in 1..=8u16 {
            for b in 1..=8u16 {
                let x = candidate("a", a);
                let y = candidate("b", b);
                let r = rank(&scope(), vec![x.clone(), y.clone()], 2, false).unwrap();
                assert_eq!(r, rank(&scope(), vec![y, x], 2, false).unwrap());
                assert_eq!(r[0].candidate.key, if a <= b { "a" } else { "b" });
            }
        }
    }

    #[test]
    fn decision_is_opt_in_and_abstain_is_not_zero() {
        let a = candidate("a", 1);
        let mut b = candidate("b", 2);
        b.decision = Some(receipt("b", Decision::ScoreBps(0)));
        let mut c = candidate("c", 3);
        c.decision = Some(receipt("c", Decision::Abstain));
        let input = vec![a, b, c];
        let normal = rank(&scope(), input.clone(), 3, false).unwrap();
        assert_eq!(normal[0].candidate.key, "a");
        let reranked = rank(&scope(), input, 3, true).unwrap();
        assert_eq!(reranked[0].candidate.key, "b");
        assert_eq!(
            reranked[2].candidate.decision.as_ref().unwrap().decision,
            Decision::Abstain
        );
    }

    #[test]
    fn exhaustive_binding_product() {
        for mask in 0u16..256 {
            let mut c = candidate("bound", 2);
            let mut r = receipt("bound", Decision::ScoreBps(5000));
            if mask & 1 != 0 {
                c.workspace[0] ^= 1;
            }
            if mask & 2 != 0 {
                c.snapshot[0] ^= 1;
            }
            if mask & 4 != 0 {
                r.scope.workspace[0] ^= 1;
            }
            if mask & 8 != 0 {
                r.scope.snapshot[0] ^= 1;
            }
            if mask & 16 != 0 {
                r.scope.predicate[0] ^= 1;
            }
            if mask & 32 != 0 {
                r.scope.provider_profile[0] ^= 1;
            }
            if mask & 64 != 0 {
                r.key.push('x');
            }
            if mask & 128 != 0 {
                r.input[0] ^= 1;
            }
            c.decision = Some(r);
            for rerank in [false, true] {
                let result = rank(&scope(), vec![candidate("a", 1), c.clone()], 1, rerank);
                assert_eq!(result.is_ok(), mask == 0, "mask {mask}, rerank {rerank}");
            }
        }
    }

    #[test]
    fn rejects_stale_malformed_and_over_budget() {
        let mut other = candidate("other", 1);
        other.decision = Some(receipt("original", Decision::ScoreBps(5000)));
        assert_eq!(
            rank(&scope(), vec![other], 1, true),
            Err(RankError::ScopeMismatch)
        );
        let oversized: Vec<_> = (0..=MAX_CANDIDATES)
            .map(|i| candidate(&i.to_string(), 1))
            .collect();
        assert_eq!(rank(&scope(), oversized, 1, false), Err(RankError::Budget));
        assert_eq!(
            rank(&scope(), vec![candidate("a", 0)], 1, false),
            Err(RankError::InvalidRank)
        );
        assert_eq!(rank(&scope(), vec![], 0, false), Err(RankError::Budget));
        let mut stale = candidate("a", 1);
        stale.snapshot = [9; 32];
        assert_eq!(
            rank(&scope(), vec![stale], 1, false),
            Err(RankError::ScopeMismatch)
        );
        let mut bad = candidate("bad", 1);
        bad.decision = Some(receipt("bad", Decision::ScoreBps(10_001)));
        assert_eq!(
            rank(&scope(), vec![bad], 1, true),
            Err(RankError::InvalidDecision)
        );
    }

    fn item<'a>(key: &str, payload: &'a [u8], rank: u16) -> Item<'a> {
        Item {
            candidate: Candidate {
                key: key.into(),
                workspace: [1; 32],
                snapshot: [2; 32],
                input: payload_digest(payload),
                lexical_rank: Some(rank),
                vector_rank: None,
                ontology_rank: None,
                decision: None,
            },
            payload,
        }
    }

    fn provider_scope() -> Scope {
        Scope {
            workspace: [1; 32],
            snapshot: [2; 32],
            predicate: predicate_digest("actor"),
            provider_profile: LiteralProvider.profile(),
        }
    }

    #[test]
    fn local_provider_reranks_and_keeps_abstention() {
        let items = [
            item("a", b"other", 1),
            item("b", b"actor heap", 2),
            item("c", &[255], 3),
        ];
        let result =
            evaluate_local(&mut LiteralProvider, &provider_scope(), "actor", &items, 3).unwrap();
        assert_eq!(
            result
                .iter()
                .map(|r| r.candidate.key.as_str())
                .collect::<Vec<_>>(),
            ["b", "a", "c"]
        );
        assert_eq!(
            result[2].candidate.decision.as_ref().unwrap().decision,
            Decision::Abstain
        );
    }

    #[test]
    fn rejects_invalid_batches_before_provider_call() {
        struct Spy {
            calls: usize,
        }
        impl DecisionProvider for Spy {
            fn profile(&self) -> Digest {
                LiteralProvider.profile()
            }
            fn evaluate(&mut self, request: &Request<'_>) -> Result<Vec<Receipt>, ProviderError> {
                self.calls += 1;
                LiteralProvider.evaluate(request)
            }
        }
        let mut provider = Spy { calls: 0 };
        let mut bad = item("b", b"actor", 2);
        bad.candidate.input[0] ^= 1;
        assert_eq!(
            evaluate_local(&mut provider, &provider_scope(), "actor", &[bad], 1),
            Err(ProviderError::Input)
        );
        let good = [item("a", b"actor", 1)];
        assert_eq!(
            evaluate_local(&mut provider, &provider_scope(), "different", &good, 1),
            Err(ProviderError::Scope)
        );
        assert_eq!(provider.calls, 0);
    }

    #[test]
    fn digest_domains_separate_identical_bytes() {
        assert_ne!(predicate_digest("actor"), payload_digest(b"actor"));
    }
}
