//! Host-only reference fusion. Scores are retrieval signals, never facts or authority.
//! No provider invocation, network, or writes. Callers must authorize and scope retrieval
//! before supplying candidate inputs; digest equality is binding, not authentication.
use std::collections::BTreeSet;

pub type Digest = [u8; 32];
pub const MAX_CANDIDATES: usize = 4096;
pub const MAX_RESULTS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// Caller-authorized repository/workspace identity, not an authentication token.
    pub workspace: Digest,
    pub snapshot: Digest,
    pub predicate: Digest,
    pub provider_profile: Digest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Provider-reported score, not a calibrated probability or a proof.
    ScoreBps(u16),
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

/// Reciprocal-rank fusion in fixed-point integer units. Missing signals
/// contribute zero; equal ranks are allowed. Decisions remain separate.
fn contribution(rank: Option<u16>) -> Result<u64, RankError> {
    match rank {
        None => Ok(0),
        Some(r) if r > 0 && usize::from(r) <= MAX_CANDIDATES => Ok(1_000_000 / (60 + u64::from(r))),
        Some(_) => Err(RankError::InvalidRank),
    }
}

fn decision_score(candidate: &Candidate) -> Option<u16> {
    match candidate.decision.as_ref().map(|r| &r.decision) {
        Some(Decision::ScoreBps(score)) => Some(*score),
        _ => None,
    }
}

/// Validate the entire batch before returning any result. Reranking is opt-in:
/// scored results precede unknown results only when explicitly requested.
/// A score of zero and abstention remain different states. No filtering or
/// authorization decision is made by this function.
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
            if &receipt.scope != scope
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
        for a in 1..=8 {
            for b in 1..=8 {
                let x = candidate("a", a);
                let y = candidate("b", b);
                let r = rank(&scope(), vec![x.clone(), y.clone()], 2, false).unwrap();
                assert_eq!(r, rank(&scope(), vec![y, x], 2, false).unwrap());
                assert_eq!(r[0].candidate.key, if a <= b { "a" } else { "b" });
            }
        }
    }

    #[test]
    fn decision_is_opt_in_and_unknown_is_not_zero() {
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
    fn rejects_stale_and_malformed_receipts_even_below_limit() {
        for field in 0..6 {
            let mut bad = candidate("bad", 2);
            let mut r = receipt("bad", Decision::ScoreBps(9000));
            match field {
                0 => r.scope.snapshot[0] ^= 1,
                1 => r.scope.predicate[0] ^= 1,
                2 => r.scope.provider_profile[0] ^= 1,
                3 => r.input[0] ^= 1,
                4 => r.scope.workspace[0] ^= 1,
                _ => r.key.push('x'),
            }
            bad.decision = Some(r);
            assert_eq!(
                rank(&scope(), vec![candidate("good", 1), bad], 1, false),
                Err(RankError::ScopeMismatch)
            );
        }
        let mut bad = candidate("bad", 1);
        bad.decision = Some(receipt("bad", Decision::ScoreBps(10001)));
        assert_eq!(
            rank(&scope(), vec![bad], 1, true),
            Err(RankError::InvalidDecision)
        );
    }

    #[test]
    fn exhaustive_binding_product() {
        // Eight independent validity dimensions. Every nonempty defect mask
        // must be rejected, even when the result limit would hide the bad row.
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
    fn rejects_same_content_replay_and_over_budget() {
        let mut other = candidate("other", 1);
        other.decision = Some(receipt("original", Decision::ScoreBps(5000)));
        assert_eq!(
            rank(&scope(), vec![other], 1, true),
            Err(RankError::ScopeMismatch)
        );
        let oversized = (0..=MAX_CANDIDATES)
            .map(|i| candidate(&i.to_string(), 1))
            .collect();
        assert_eq!(rank(&scope(), oversized, 1, false), Err(RankError::Budget));
    }

    #[test]
    fn rejects_ambiguous_or_out_of_budget_candidates() {
        let a = candidate("a", 1);
        assert_eq!(
            rank(&scope(), vec![a.clone(), a], 2, false),
            Err(RankError::DuplicateKey)
        );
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
    }
}
