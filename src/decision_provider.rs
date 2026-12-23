//! Host-only decision provider boundary. No network implementation or implicit I/O.
use crate::hybrid_rank::{rank, Candidate, Decision, Digest, RankError, Ranked, Receipt, Scope};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_BATCH: usize = 64;
pub const MAX_PREDICATE: usize = 8192;
pub const MAX_PAYLOAD: usize = 65536;
pub const MAX_TOTAL: usize = 1024 * 1024;

/// A trusted host must choose the provider and scope; a model cannot supply them.
/// This trait is an integration boundary, not a sandbox for provider code.
pub trait DecisionProvider {
    fn profile(&self) -> Digest;
    fn evaluate(&mut self, request: &Request<'_>) -> Result<Vec<Receipt>, ProviderError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderError {
    Budget,
    Scope,
    Input,
    Response,
    Rank(RankError),
    Unavailable,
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
    digest(b"atto-index:predicate:v1\0", predicate.as_bytes())
}

pub fn payload_digest(payload: &[u8]) -> Digest {
    digest(b"atto-index:decision-input:v1\0", payload)
}

/// Offline-only caller entry point. The provider implementation is trusted code;
/// do not attach a remote transport without a separate outbound policy boundary.
/// Checks all input bytes before invocation and validates the complete response
/// before ranking. No partial score publication, silent fallback or fact writes.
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
            || &receipt.scope != scope
            || matches!(receipt.decision, Decision::ScoreBps(score) if score > 10_000)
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

/// Deterministic local lexical baseline for qualification only, not semantic AI.
/// Exact UTF-8 substring match, with invalid UTF-8 represented as abstention.
/// A real local model can implement the same interface without changing ranking.
pub struct LiteralProvider;

impl DecisionProvider for LiteralProvider {
    fn profile(&self) -> Digest {
        digest(b"atto-index:provider:v1\0", b"literal-substring-v1")
    }

    fn evaluate(&mut self, request: &Request<'_>) -> Result<Vec<Receipt>, ProviderError> {
        Ok(request
            .items
            .iter()
            .map(|item| {
                let decision = match std::str::from_utf8(item.payload) {
                    Ok(text) if text.contains(request.predicate) => Decision::ScoreBps(10000),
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
            workspace: [1; 32],
            snapshot: [2; 32],
            predicate: predicate_digest("actor"),
            provider_profile: LiteralProvider.profile(),
        }
    }

    fn item<'a>(key: &str, payload: &'a [u8], rank: u16) -> Item<'a> {
        Item {
            candidate: Candidate {
                key: key.into(),
                workspace: scope().workspace,
                snapshot: scope().snapshot,
                input: payload_digest(payload),
                lexical_rank: Some(rank),
                vector_rank: None,
                ontology_rank: None,
                decision: None,
            },
            payload,
        }
    }

    struct Spy {
        calls: usize,
        defect: u8,
    }

    impl DecisionProvider for Spy {
        fn profile(&self) -> Digest {
            LiteralProvider.profile()
        }
        fn evaluate(&mut self, request: &Request<'_>) -> Result<Vec<Receipt>, ProviderError> {
            self.calls += 1;
            let mut result = LiteralProvider.evaluate(request)?;
            match self.defect {
                1 => {
                    result.pop();
                }
                2 => {
                    result[1] = result[0].clone();
                }
                3 => {
                    result[1].input[0] ^= 1;
                }
                4 => {
                    result[1].scope.workspace[0] ^= 1;
                }
                5 => {
                    result[1].decision = Decision::ScoreBps(10001);
                }
                6 => {
                    result[1].key = "unexpected".into();
                }
                7 => return Err(ProviderError::Unavailable),
                _ => result.reverse(),
            }
            Ok(result)
        }
    }

    #[test]
    fn local_provider_reranks_and_keeps_abstention() {
        let items = [
            item("a", b"other", 1),
            item("b", b"actor heap", 2),
            item("c", &[255], 3),
        ];
        let result = evaluate_local(&mut LiteralProvider, &scope(), "actor", &items, 3).unwrap();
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
        let mut provider = Spy {
            calls: 0,
            defect: 0,
        };
        let mut bad = item("b", b"actor", 2);
        bad.candidate.input[0] ^= 1;
        assert_eq!(
            evaluate_local(&mut provider, &scope(), "actor", &[bad], 1),
            Err(ProviderError::Input)
        );
        let good = [item("a", b"actor", 1)];
        assert_eq!(
            evaluate_local(&mut provider, &scope(), "different", &good, 1),
            Err(ProviderError::Scope)
        );
        let duplicate = [item("a", b"actor", 1), item("a", b"other", 2)];
        assert_eq!(
            evaluate_local(&mut provider, &scope(), "actor", &duplicate, 1),
            Err(ProviderError::Input)
        );
        assert!(evaluate_local(&mut provider, &scope(), "actor", &good, 0).is_err());
        assert_eq!(provider.calls, 0);
    }

    #[test]
    fn complete_response_or_no_ranking_even_below_limit() {
        let items = [item("a", b"actor", 1), item("b", b"other", 2)];
        for defect in 0..8 {
            let mut provider = Spy { calls: 0, defect };
            let outcome = evaluate_local(&mut provider, &scope(), "actor", &items, 1);
            assert_eq!(outcome.is_ok(), defect == 0);
            assert_eq!(provider.calls, 1);
        }
    }

    #[test]
    fn aggregate_and_single_payload_budgets() {
        let mut provider = Spy {
            calls: 0,
            defect: 0,
        };
        let bytes = vec![b'a'; MAX_PAYLOAD + 1];
        assert_eq!(
            evaluate_local(&mut provider, &scope(), "actor", &[item("a", &bytes, 1)], 1),
            Err(ProviderError::Budget)
        );
        let items: Vec<_> = (0..17)
            .map(|i| item(&i.to_string(), &bytes[..MAX_PAYLOAD], 1))
            .collect();
        assert_eq!(
            evaluate_local(&mut provider, &scope(), "actor", &items, 1),
            Err(ProviderError::Budget)
        );
        assert_eq!(provider.calls, 0);
    }

    #[test]
    fn digest_domains_separate_identical_bytes() {
        assert_ne!(predicate_digest("actor"), payload_digest(b"actor"));
    }
}
