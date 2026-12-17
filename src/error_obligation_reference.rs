//! Bounded single-invocation error-obligation reference, not a proof or producer.
//! Exact nominal equality here is a restricted model, not Atto catch semantics.
use crate::error_flow_reference::{BoundaryKind, RecoverableEvent};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_SLOTS: usize = 4;
const MAX_NODES: usize = 256;
const MAX_EDGES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obligation {
    pub channel: RecoverableEvent,
    /// Opaque digest of a declared nominal identity, not authenticated type evidence.
    pub nominal: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Pass,
    Issue(usize),
    /// Convert a pending ordinary throw to Err without changing its identity or owner.
    Trap(usize),
    Claim { slot: usize, channel: RecoverableEvent, nominal: String },
    Discharge(usize),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit { Return, ErrorResponse, Transfer(usize), Panic, Cancel, Gap }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node { Step { action: Action, targets: Vec<usize> }, Exit(Exit) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State { Fresh=0, Pending=1, Claimed=2, Discharged=3 }
fn state(bits: usize, slot: usize) -> State {
    match (bits>>(slot*2))&3 {
        0=>State::Fresh, 1=>State::Pending, 2=>State::Claimed, _=>State::Discharged,
    }
}
fn set(bits: usize, slot: usize, next: State) -> usize {
    (bits & !(3<<(slot*2))) | ((next as usize)<<(slot*2))
}
// Conversion provenance is separate from the original nominal identity and state.
fn converted(bits:usize,slots:usize,slot:usize)->bool { bits & (1usize << (2*slots+slot)) != 0 }
fn effective_channel(bits:usize,inventory:&[Obligation],slot:usize)->RecoverableEvent {
    if converted(bits,inventory.len(),slot){RecoverableEvent::Err}else{inventory[slot].channel}
}
fn live(s: State) -> bool { matches!(s, State::Pending|State::Claimed) }
fn digest(s: &str)->bool {
    s.len()==64 && s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finding {
    Reissued, ClaimNotPending, ClaimIdentityMismatch, DischargeNotClaimed,
    TrapNotPending, TrapWrongChannel,
    OutstandingAtReturn, OutstandingAtResponse, TransferNotLive,
    ClosedTransfer, OtherOutstandingAtTransfer, PanicCleanupUnknown,
    CancelCleanupUnknown, Gap,
    /// Candidate terminal only; never a verified proof of successful handling.
    ReturnWithoutLive, ResponseWithoutLive, CallableTransferCandidate,
}
/// Shortest structural evidence for a finding and (where applicable) one
/// obligation slot. State and path are pre-action at the finding node.
/// Slot IDs are local to this inventory; they are not source or runtime IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingWitness {
    pub finding: Finding,
    pub slot: Option<usize>,
    pub node: usize,
    pub pending_slots: Vec<usize>,
    pub claimed_slots: Vec<usize>,
    /// Slots whose original throw has been converted to Err, including discharged slots.
    pub converted_slots: Vec<usize>,
    pub node_count: usize,
    pub nodes: Option<Vec<usize>>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub findings: BTreeSet<Finding>,
    pub witnesses: Vec<FindingWitness>,
    pub reachable_states: usize,
    pub possible_cycle: bool,
    pub complete: bool,
    pub proof_available: bool,
}

fn advance(bits:usize, action:&Action, inventory:&[Obligation])->Result<usize,Finding>{
    match action {
        Action::Pass=>Ok(bits),
        Action::Issue(slot)=>if state(bits,*slot)==State::Fresh{
            Ok(set(bits,*slot,State::Pending))
        }else{Err(Finding::Reissued)},
        Action::Trap(slot)=>{
            if state(bits,*slot)!=State::Pending{return Err(Finding::TrapNotPending);}
            if effective_channel(bits,inventory,*slot)!=RecoverableEvent::Throw{
                return Err(Finding::TrapWrongChannel);
            }
            Ok(bits | (1usize << (2*inventory.len()+*slot)))
        },
        Action::Claim{slot,channel,nominal}=>{
            if state(bits,*slot)!=State::Pending{return Err(Finding::ClaimNotPending);}
            let expected=&inventory[*slot];
            if effective_channel(bits,inventory,*slot)!=*channel||expected.nominal!=*nominal{return Err(Finding::ClaimIdentityMismatch);}
            Ok(set(bits,*slot,State::Claimed))
        }
        Action::Discharge(slot)=>if state(bits,*slot)==State::Claimed{
            Ok(set(bits,*slot,State::Discharged))
        }else{Err(Finding::DischargeNotClaimed)},
    }
}


/// Local structural occurrence identity. The owner is retained by every token,
/// so even a destroyed ledger cannot have its identity reused while a token lives.
/// Not a serialized ID, authenticated handler receipt, or cross-thread authority.
pub mod occurrence {
    use super::{advance, digest, effective_channel, live, state, Action, Obligation, RecoverableEvent, State, MAX_SLOTS};
    use std::rc::Rc;

    #[derive(Clone, Debug)]
    pub struct Token {
        owner: Rc<()>,
        slot: usize,
        sequence: u64,
    }
    impl Token {
        pub fn slot(&self) -> usize { self.slot }
        pub fn sequence(&self) -> u64 { self.sequence }
    }

    /// Refusal does not discharge or consume the caller's original obligation.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum RefusalReason {
        WrongPath,
        SequenceExhausted,
        InvalidNominal,
        Capacity,
        InternalTransition,
        InvalidPrimary,
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Unadmitted {
        pub reason: RefusalReason,
        pub origin: Obligation,
    }

    struct Entry {
        sequence: u64,
        origin: Obligation,
        bits: usize,
        // Full local occurrence identity, not merely a reusable slot.
        primary: Option<(usize, u64)>,
    }

    /// Reuse the existing one-slot transition rules, not an alternate checker.
    /// Bounded live storage; retired tokens cannot revive or discharge new errors.
    pub struct Ledger {
        owner: Rc<()>,
        path: String,
        slots: [Option<Entry>; MAX_SLOTS],
        capacity: usize,
        limit: u64,
        issued: u64,
    }
    /// Single-threaded structural handoff; Rc tokens intentionally remain !Send.
    /// This is not a runtime mailbox, authenticated supervisor capability, or
    /// guarantee against a caller dropping an outstanding ledger.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum HandoffState { Offered, Claimed, Returned }

    #[must_use = "an offered ledger retains responsibility until explicitly claimed or returned"]
    pub struct Handoff {
        ledger: Option<Ledger>,
        state: HandoffState,
    }
    impl Handoff {
        pub fn state(&self) -> HandoffState { self.state }
        pub fn outstanding(&self) -> usize {
            self.ledger.as_ref().map_or(0, Ledger::outstanding)
        }
        fn take(&mut self, path: &str, outcome: HandoffState) -> Option<Ledger> {
            if self.state != HandoffState::Offered || self.ledger.as_ref()?.path != path {
                return None;
            }
            let ledger = self.ledger.take()?;
            self.state = outcome;
            Some(ledger)
        }
        /// Caller-supplied path binding only; not recipient authentication.
        pub fn claim(&mut self, path: &str) -> Option<Ledger> {
            self.take(path, HandoffState::Claimed)
        }
        /// Cancellation before claim returns the entire original ledger.
        /// Cancellation after claim cannot revoke or duplicate responsibility.
        pub fn cancel(&mut self, path: &str) -> Option<Ledger> {
            self.take(path, HandoffState::Returned)
        }
    }
    impl Ledger {
        /// Move the complete ledger, including retained ancestry, into escrow.
        pub fn offer(self) -> Handoff {
            Handoff { ledger: Some(self), state: HandoffState::Offered }
        }
        pub fn new(path: String, capacity: usize, limit: u64) -> Result<Self, &'static str> {
            if !digest(&path) || !(1..=MAX_SLOTS).contains(&capacity)
                || limit == 0 || limit > i64::MAX as u64 {
                return Err("invalid occurrence ledger bounds");
            }
            Ok(Self { owner: Rc::new(()), path, slots: std::array::from_fn(|_| None),
                capacity, limit, issued: 0 })
        }

        pub fn issued(&self) -> u64 { self.issued }
        pub fn outstanding(&self) -> usize {
            self.slots.iter().flatten().filter(|e| live(state(e.bits, 0))).count()
        }
        /// Compatibility-only lossy admission. Responsibility-bearing callers
        /// must use issue_preserving and retain any returned unadmitted origin.
        pub fn issue(&mut self, path: &str, origin: Obligation) -> Option<Token> {
            self.issue_preserving(path, origin).ok()
        }

        /// Admit exactly once or return the original owned value without cloning.
        /// Every refusal precedes publication and leaves ledger state unchanged.
        pub fn issue_preserving(&mut self, path: &str, origin: Obligation) -> Result<Token, Unadmitted> {
            self.issue_linked(path, origin, None)
        }

        /// A secondary cleanup error is independently accountable. Its primary
        /// must be live in this ledger; the link pins primary provenance until
        /// the child is retired. Refusals return the incoming owned origin.
        pub fn issue_cleanup_preserving(&mut self, path: &str, primary: &Token, origin: Obligation) -> Result<Token, Unadmitted> {
            if self.path != path {
                return Err(Unadmitted { reason: RefusalReason::WrongPath, origin });
            }
            let Some(slot) = self.resolve(path, primary) else {
                return Err(Unadmitted { reason: RefusalReason::InvalidPrimary, origin });
            };
            if !self.slots[slot].as_ref().is_some_and(|e| live(state(e.bits, 0))) {
                return Err(Unadmitted { reason: RefusalReason::InvalidPrimary, origin });
            }
            self.issue_linked(path, origin, Some((slot, primary.sequence)))
        }

        fn issue_linked(&mut self, path: &str, origin: Obligation, primary: Option<(usize, u64)>) -> Result<Token, Unadmitted> {
            let reason = if self.path != path {
                Some(RefusalReason::WrongPath)
            } else if self.issued >= self.limit {
                Some(RefusalReason::SequenceExhausted)
            } else if !digest(&origin.nominal) {
                Some(RefusalReason::InvalidNominal)
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(Unadmitted { reason, origin });
            }
            let Some(slot) = self.slots[..self.capacity].iter().position(Option::is_none) else {
                return Err(Unadmitted { reason: RefusalReason::Capacity, origin });
            };
            let Some(sequence) = self.issued.checked_add(1) else {
                return Err(Unadmitted { reason: RefusalReason::SequenceExhausted, origin });
            };
            let Ok(bits) = advance(0, &Action::Issue(0), std::slice::from_ref(&origin)) else {
                return Err(Unadmitted { reason: RefusalReason::InternalTransition, origin });
            };
            let token = Token { owner: Rc::clone(&self.owner), slot, sequence };
            self.slots[slot] = Some(Entry { sequence, origin, bits, primary });
            self.issued = sequence;
            Ok(token)
        }
        fn resolve(&self, path: &str, token: &Token) -> Option<usize> {
            if self.path != path || !Rc::ptr_eq(&self.owner, &token.owner) || token.slot >= self.capacity {
                return None;
            }
            let e = self.slots[token.slot].as_ref()?;
            (e.sequence == token.sequence).then_some(token.slot)
        }
        /// Resolve an immediate primary even after discharge, while pinned by a child.
        pub fn primary(&self, path: &str, child: &Token) -> Option<Token> {
            let e = self.slots[self.resolve(path, child)?].as_ref()?;
            let (slot, sequence) = e.primary?;
            let token = Token { owner: Rc::clone(&self.owner), slot, sequence };
            self.resolve(path, &token)?;
            Some(token)
        }

        pub fn effective_channel(&self, path: &str, token: &Token) -> Option<RecoverableEvent> {
            let e = self.slots[self.resolve(path, token)?].as_ref()?;
            Some(effective_channel(e.bits, std::slice::from_ref(&e.origin), 0))
        }
        fn apply(&mut self, path: &str, token: &Token, action: Action) -> bool {
            let Some(slot) = self.resolve(path, token) else { return false; };
            let Some(e) = self.slots[slot].as_mut() else { return false; };
            let Ok(next) = advance(e.bits, &action, std::slice::from_ref(&e.origin)) else { return false; };
            e.bits = next;
            true
        }
        pub fn trap(&mut self, path: &str, token: &Token) -> bool {
            self.apply(path, token, Action::Trap(0))
        }
        /// A restricted exact nominal match only. Not evidence of actual handler selection.
        pub fn claim(&mut self, path: &str, token: &Token, channel: RecoverableEvent, nominal: String) -> bool {
            self.apply(path, token, Action::Claim { slot: 0, channel, nominal })
        }
        /// Separate modeled disposition; not a proof that recovery actually ran.
        pub fn discharge(&mut self, path: &str, token: &Token) -> bool {
            self.apply(path, token, Action::Discharge(0))
        }
        pub fn retire(&mut self, path: &str, token: &Token) -> bool {
            let Some(slot) = self.resolve(path, token) else { return false; };
            if self.slots[slot].as_ref().map(|e| state(e.bits, 0)) != Some(State::Discharged) {
                return false;
            }
            // Discharged children still pin their primary until retirement.
            // Because every child is issued later than its primary, links are
            // acyclic; direct-child exclusion transitively preserves ancestry.
            if self.slots.iter().flatten().any(|e| e.primary == Some((slot, token.sequence))) {
                return false;
            }
            self.slots[slot] = None;
            true
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn origin() -> Obligation {
            Obligation { channel: RecoverableEvent::Throw, nominal: "a".repeat(64) }
        }
        #[test]
        fn repeated_occurrence_and_sibling_conservation() {
            let path = "b".repeat(64);
            let stale = "c".repeat(64);
            let mut ledger = Ledger::new(path.clone(), 2, 10002).unwrap();
            let anchor = ledger.issue(&path, origin()).unwrap();
            let mut other = Ledger::new(path.clone(), 2, 1).unwrap();
            let foreign = other.issue(&path, origin()).unwrap();
            assert_eq!((foreign.slot(),foreign.sequence()), (anchor.slot(),anchor.sequence()));
            drop(other);
            assert!(!ledger.trap(&path, &foreign));
            assert!(!ledger.retire(&path, &anchor));
            let mut old: Option<Token> = None;
            for i in 0..10000 {
                let t = ledger.issue(&path, origin()).unwrap();
                assert_eq!(t.sequence(), i+2);
                assert_ne!(t.slot(), anchor.slot());
                assert!(ledger.issue(&path, origin()).is_none());
                assert_eq!(ledger.issued(), i+2);
                assert!(ledger.issue(&stale, origin()).is_none());
                if let Some(ref o) = old {
                    assert_eq!(o.slot(), t.slot());
                    assert_ne!(o.sequence(), t.sequence());
                    assert_eq!(ledger.effective_channel(&path, o), None);
                    assert!(!ledger.trap(&path, o));
                    assert!(!ledger.claim(&path, o, RecoverableEvent::Err, origin().nominal));
                    assert!(!ledger.discharge(&path, o));
                    assert!(!ledger.retire(&path, o));
                }
                assert_eq!(ledger.outstanding(), 2);
                assert!(!ledger.retire(&path, &t));
                assert!(!ledger.trap(&stale, &t));
                assert!(ledger.trap(&path, &t));
                assert!(!ledger.trap(&path, &t));
                assert_eq!(ledger.effective_channel(&path, &t), Some(RecoverableEvent::Err));
                assert!(!ledger.claim(&path, &t, RecoverableEvent::Throw, origin().nominal));
                assert!(!ledger.claim(&path, &t, RecoverableEvent::Err, "d".repeat(64)));
                assert!(ledger.claim(&path, &t, RecoverableEvent::Err, origin().nominal));
                assert_eq!(ledger.outstanding(), 2);
                assert!(!ledger.retire(&path, &t));
                assert!(ledger.discharge(&path, &t));
                assert!(!ledger.discharge(&path, &t));
                assert!(ledger.retire(&path, &t));
                assert!(!ledger.retire(&path, &t));
                assert_eq!(ledger.outstanding(), 1);
                assert_eq!(ledger.effective_channel(&path, &anchor), Some(RecoverableEvent::Throw));
                old = Some(t);
            }
            let last = ledger.issue(&path, origin()).unwrap();
            assert_eq!(last.sequence(), 10002);
            assert!(ledger.claim(&path, &last, RecoverableEvent::Throw, origin().nominal));
            assert!(ledger.discharge(&path, &last));
            assert!(ledger.retire(&path, &last));
            assert!(ledger.issue(&path, origin()).is_none());
            assert_eq!(ledger.issued(), 10002);
            assert!(ledger.claim(&path, &anchor, RecoverableEvent::Throw, origin().nominal));
            assert!(ledger.discharge(&path, &anchor));
            assert!(ledger.retire(&path, &anchor));
            assert_eq!(ledger.outstanding(), 0);
            assert!(ledger.issue(&path, origin()).is_none());
        }
        #[test]
        fn preserving_refusals_return_original_and_allow_retry() {
            let p = "b".repeat(64);
            let stale = "c".repeat(64);
            for channel in [RecoverableEvent::Throw, RecoverableEvent::Raise, RecoverableEvent::Err] {
                let mut ledger = Ledger::new(p.clone(), 1, 2).unwrap();
                let anchor = ledger.issue_preserving(&p, origin()).unwrap();
                let candidate = Obligation { channel, nominal: "d".repeat(64) };
                let storage = candidate.nominal.as_ptr();
                let rejected = ledger.issue_preserving(&stale, candidate).unwrap_err();
                assert_eq!(rejected.reason, RefusalReason::WrongPath);
                assert_eq!(rejected.origin.channel, channel);
                assert_eq!(rejected.origin.nominal.as_ptr(), storage);
                let rejected = ledger.issue_preserving(&p, rejected.origin).unwrap_err();
                assert_eq!(rejected.reason, RefusalReason::Capacity);
                assert_eq!(rejected.origin.nominal.as_ptr(), storage);
                assert_eq!((ledger.issued(), ledger.outstanding()), (1, 1));
                assert_eq!(ledger.effective_channel(&p, &anchor), Some(RecoverableEvent::Throw));
                assert!(ledger.claim(&p, &anchor, RecoverableEvent::Throw, origin().nominal));
                assert!(ledger.discharge(&p, &anchor));
                assert!(ledger.retire(&p, &anchor));
                let retry = ledger.issue_preserving(&p, rejected.origin).unwrap();
                assert_eq!(retry.sequence(), 2);
                assert_eq!(ledger.effective_channel(&p, &retry), Some(channel));
                assert_eq!(ledger.slots[retry.slot()].as_ref().unwrap().origin.nominal.as_ptr(), storage);
                assert!(!ledger.discharge(&p, &anchor));
                let exhausted = origin();
                let exhausted_storage = exhausted.nominal.as_ptr();
                let refused = ledger.issue_preserving(&p, exhausted).unwrap_err();
                assert_eq!(refused.reason, RefusalReason::SequenceExhausted);
                assert_eq!(refused.origin.nominal.as_ptr(), exhausted_storage);
                assert_eq!((ledger.issued(), ledger.outstanding()), (2, 1));
            }
            let mut ledger = Ledger::new(p.clone(), 1, 1).unwrap();
            let bad = Obligation { channel: RecoverableEvent::Err, nominal: "invalid".into() };
            let storage = bad.nominal.as_ptr();
            let rejected = ledger.issue_preserving(&p, bad).unwrap_err();
            assert_eq!(rejected.reason, RefusalReason::InvalidNominal);
            assert_eq!(rejected.origin.nominal.as_ptr(), storage);
            assert_eq!((ledger.issued(), ledger.outstanding()), (0, 0));
        }
        #[test]
        fn nested_cleanup_preserves_primary_and_refused_origin() {
            let p = "b".repeat(64);
            for channel in [RecoverableEvent::Throw, RecoverableEvent::Raise, RecoverableEvent::Err] {
                for claim_primary in [false, true] {
                    let mut ledger = Ledger::new(p.clone(), 3, 5).unwrap();
                    let root = ledger.issue_preserving(&p, origin()).unwrap();
                    assert!(ledger.trap(&p, &root));
                    if claim_primary {
                        assert!(ledger.claim(&p, &root, RecoverableEvent::Err, origin().nominal));
                    }
                    let child_origin = Obligation { channel, nominal: "d".repeat(64) };
                    let child = ledger.issue_cleanup_preserving(&p, &root, child_origin).unwrap();
                    let leaf = ledger.issue_cleanup_preserving(&p, &child, origin()).unwrap();
                    let link = ledger.primary(&p, &child).unwrap();
                    assert_eq!((link.slot(), link.sequence()), (root.slot(), root.sequence()));
                    let link = ledger.primary(&p, &leaf).unwrap();
                    assert_eq!((link.slot(), link.sequence()), (child.slot(), child.sequence()));
                    assert_eq!(ledger.outstanding(), 3);
                    assert_eq!(ledger.effective_channel(&p, &root), Some(RecoverableEvent::Err));
                    let refused = origin();
                    let storage = refused.nominal.as_ptr();
                    let refused = ledger.issue_cleanup_preserving(&p, &child, refused).unwrap_err();
                    assert_eq!(refused.reason, RefusalReason::Capacity);
                    assert_eq!(refused.origin.nominal.as_ptr(), storage);
                    assert_eq!((ledger.issued(), ledger.outstanding()), (3, 3));
                    if !claim_primary {
                        assert!(ledger.claim(&p, &root, RecoverableEvent::Err, origin().nominal));
                    }
                    assert!(ledger.discharge(&p, &root));
                    assert!(!ledger.retire(&p, &root));
                    let refused = ledger.issue_cleanup_preserving(&p, &root, refused.origin).unwrap_err();
                    assert_eq!(refused.reason, RefusalReason::InvalidPrimary);
                    assert_eq!(refused.origin.nominal.as_ptr(), storage);
                    assert!(ledger.claim(&p, &child, channel, "d".repeat(64)));
                    assert!(ledger.discharge(&p, &child));
                    assert!(!ledger.retire(&p, &child));
                    assert!(ledger.claim(&p, &leaf, RecoverableEvent::Throw, origin().nominal));
                    assert!(ledger.discharge(&p, &leaf));
                    assert_eq!(ledger.outstanding(), 0);
                    assert!(!ledger.retire(&p, &root));
                    assert!(ledger.retire(&p, &leaf));
                    assert!(ledger.retire(&p, &child));
                    assert!(ledger.retire(&p, &root));
                    let reused = ledger.issue_preserving(&p, origin()).unwrap();
                    assert_eq!(reused.slot(), root.slot());
                    let refused = ledger.issue_cleanup_preserving(&p, &root, refused.origin).unwrap_err();
                    assert_eq!(refused.reason, RefusalReason::InvalidPrimary);
                    assert_eq!(refused.origin.nominal.as_ptr(), storage);
                    let mut foreign = Ledger::new(p.clone(), 1, 1).unwrap();
                    let foreign_root = foreign.issue_preserving(&p, origin()).unwrap();
                    let refused = ledger.issue_cleanup_preserving(&p, &foreign_root, refused.origin).unwrap_err();
                    assert_eq!(refused.reason, RefusalReason::InvalidPrimary);
                    assert_eq!(refused.origin.nominal.as_ptr(), storage);
                    let refused = ledger.issue_cleanup_preserving(&"c".repeat(64), &reused, refused.origin).unwrap_err();
                    assert_eq!(refused.reason, RefusalReason::WrongPath);
                    let retry = ledger.issue_cleanup_preserving(&p, &reused, refused.origin).unwrap();
                    assert_eq!(ledger.slots[retry.slot()].as_ref().unwrap().origin.nominal.as_ptr(), storage);
                    assert_eq!((ledger.issued(), ledger.outstanding()), (5, 2));
                    assert!(ledger.primary(&p, &reused).is_none());
                    assert!(ledger.primary(&p, &leaf).is_none());
                }
            }
        }
        #[test]
        fn handoff_preserves_causality_and_is_single_use() {
            let p = "b".repeat(64);
            let wrong = "c".repeat(64);
            for cancel in [false, true] {
                let mut ledger = Ledger::new(p.clone(), 2, 3).unwrap();
                let root = ledger.issue_preserving(&p, origin()).unwrap();
                assert!(ledger.trap(&p, &root));
                let child = ledger.issue_cleanup_preserving(&p, &root, origin()).unwrap();
                assert!(ledger.claim(&p, &root, RecoverableEvent::Err, origin().nominal));
                assert!(ledger.discharge(&p, &root));
                let mut offer = ledger.offer();
                assert_eq!(offer.state(), HandoffState::Offered);
                assert_eq!(offer.outstanding(), 1);
                assert!(offer.claim(&wrong).is_none());
                assert!(offer.cancel(&wrong).is_none());
                assert_eq!(offer.outstanding(), 1);
                let mut restored = if cancel {
                    offer.cancel(&p).unwrap()
                } else {
                    offer.claim(&p).unwrap()
                };
                assert_eq!(offer.state(), if cancel { HandoffState::Returned } else { HandoffState::Claimed });
                assert_eq!(offer.outstanding(), 0);
                assert!(offer.claim(&p).is_none());
                assert!(offer.cancel(&p).is_none());
                assert_eq!(restored.issued(), 2);
                assert_eq!(restored.outstanding(), 1);
                assert_eq!(restored.effective_channel(&p, &root), Some(RecoverableEvent::Err));
                assert_eq!(restored.primary(&p, &child).unwrap().sequence(), root.sequence());
                assert!(!restored.retire(&p, &root));
                assert!(restored.claim(&p, &child, RecoverableEvent::Throw, origin().nominal));
                assert!(restored.discharge(&p, &child));
                assert!(restored.retire(&p, &child));
                assert!(restored.retire(&p, &root));
                assert_eq!(restored.outstanding(), 0);
                assert_eq!(restored.issue_preserving(&p, origin()).unwrap().sequence(), 3);
                let mut second = restored.offer();
                assert!(offer.cancel(&p).is_none());
                assert_eq!(second.claim(&p).unwrap().outstanding(), 1);
            }
        }
        #[test]
        fn malformed_origin_and_bounds_do_not_issue() {
            let p = "b".repeat(64);
            assert!(Ledger::new(p.clone(),0,1).is_err());
            assert!(Ledger::new(p.clone(),MAX_SLOTS+1,1).is_err());
            assert!(Ledger::new(p.clone(),1,0).is_err());
            assert!(Ledger::new(p.clone(),1,(i64::MAX as u64)+1).is_err());
            let mut ledger=Ledger::new(p.clone(),1,1).unwrap();
            let bad = Obligation { channel: RecoverableEvent::Err, nominal: "bad".into() };
            assert!(ledger.issue(&p,bad).is_none());
            assert_eq!(ledger.issued(),0);
            assert_eq!(ledger.outstanding(),0);
            assert!(ledger.issue(&p,origin()).is_some());
        }
    }
}

fn record(
    witnesses:&mut BTreeMap<(Finding,Option<usize>),FindingWitness>,
    finding:Finding,slot:Option<usize>,s:usize,width:usize,slots:usize,
    predecessor:&[Option<usize>],max_nodes:usize,
){
    if witnesses.contains_key(&(finding,slot)){return;}
    let bits=s%width;
    let mut cursor=s;
    let mut node_count=1;
    let mut path=vec![s/width];
    while let Some(p)=predecessor[cursor]{
        node_count+=1;
        if node_count<=max_nodes{path.push(p/width);}
        cursor=p;
    }
    let nodes=if node_count<=max_nodes{path.reverse();Some(path)}else{None};
    witnesses.insert((finding,slot),FindingWitness{finding,slot,node:s/width,
        pending_slots:(0..slots).filter(|&i|state(bits,i)==State::Pending).collect(),
        claimed_slots:(0..slots).filter(|&i|state(bits,i)==State::Claimed).collect(),
        converted_slots:(0..slots).filter(|&i|converted(bits,slots,i)).collect(),
        node_count,nodes});
}

/// All slots represent one occurrence per invocation. Reissue is a finding,
/// not a silent reset: recurring loop events require a richer identity model.
/// The supplied graph is always partial/unattested; no positive proof result.
pub fn analyze(inventory:&[Obligation], nodes:&[Node], boundary:BoundaryKind)->Result<Report,String>{
    analyze_with_witness_budget(inventory,nodes,boundary,64)
}

/// The witness budget affects display only, never reachability or findings.
pub fn analyze_with_witness_budget(inventory:&[Obligation], nodes:&[Node], boundary:BoundaryKind,
    max_nodes:usize)->Result<Report,String>{
    if !(1..=128).contains(&max_nodes){return Err("obligation witness display budget".into());}
    if inventory.len()>MAX_SLOTS||nodes.is_empty()||nodes.len()>MAX_NODES{
        return Err("obligation graph budget".into());
    }
    if inventory.iter().any(|o|!digest(&o.nominal)){return Err("invalid nominal identity".into());}
    let mut edge_count=0usize;
    let mut has_trap=false;
    for node in nodes{
        match node{
            Node::Step{action,targets}=>{
                edge_count=edge_count.checked_add(targets.len()).ok_or("edge overflow")?;
                if targets.is_empty()||edge_count>MAX_EDGES||
                    targets.iter().any(|&t|t>=nodes.len())||
                    targets.windows(2).any(|w|w[0]>=w[1]){
                    return Err("invalid obligation edges".into());
                }
                match action{
                    Action::Pass=>{},
                    Action::Issue(s)|Action::Discharge(s) if *s<inventory.len()=>{},
                    Action::Trap(s) if *s<inventory.len()=>{has_trap=true;},
                    Action::Claim{slot,nominal,..} if *slot<inventory.len()&&digest(nominal)=>{},
                    _=>return Err("invalid obligation action".into()),
                }
            }
            Node::Exit(Exit::Transfer(s)) if *s>=inventory.len()=>return Err("invalid transfer slot".into()),
            _=>{},
        }
    }
    // Preserve the old product budget when no conversion is present. A trap
    // introduces one sticky provenance bit per slot. Bound allocation/work
    // before exploration, even when the large subgraph is unreachable.
    let width=1usize<<(inventory.len()*if has_trap{3}else{2});
    if nodes.len()*width>262144 || edge_count*width>1048576 {
        return Err("obligation product budget".into());
    }
    let mut seen=vec![false;nodes.len()*width];
    let mut indegree=vec![0usize;seen.len()];
    let mut predecessor=vec![None;seen.len()];
    let mut successors=vec![Vec::new();seen.len()];
    let mut q=VecDeque::from([0usize]);
    seen[0]=true;
    let mut witnesses=BTreeMap::new();
    while let Some(s)=q.pop_front(){
        let id=s/width;
        let bits=s%width;
        let mut emit=|f,slot|record(&mut witnesses,f,slot,s,width,inventory.len(),&predecessor,max_nodes);
        match &nodes[id]{
            Node::Step{action,targets}=>match advance(bits,action,inventory){
                Err(f)=>{
                    let slot=match action{Action::Issue(i)|Action::Discharge(i)|Action::Trap(i)=>Some(*i),
                        Action::Claim{slot,..}=>Some(*slot),Action::Pass=>None};
                    emit(f,slot);
                },
                Ok(next_bits)=>for &t in targets{
                    let next=t*width+next_bits;
                    successors[s].push(next);
                    indegree[next]+=1;
                    if !seen[next]{seen[next]=true;predecessor[next]=Some(s);q.push_back(next);}
                },
            },
            Node::Exit(exit)=>{
                let live_slots:Vec<_>=(0..inventory.len()).filter(|&i|live(state(bits,i))).collect();
                match exit{
                    Exit::Return|Exit::ErrorResponse=>{
                        let (empty,nonempty)=if *exit==Exit::Return{
                            (Finding::ReturnWithoutLive,Finding::OutstandingAtReturn)
                        }else{(Finding::ResponseWithoutLive,Finding::OutstandingAtResponse)};
                        if live_slots.is_empty(){emit(empty,None);}
                        for &slot in &live_slots{emit(nonempty,Some(slot));}
                    },
                    Exit::Transfer(slot)=>{
                        let selected=live(state(bits,*slot));
                        if !selected{emit(Finding::TransferNotLive,Some(*slot));}
                        if boundary==BoundaryKind::Closed{emit(Finding::ClosedTransfer,Some(*slot));}
                        for &other in &live_slots{
                            if other!=*slot{emit(Finding::OtherOutstandingAtTransfer,Some(other));}
                        }
                        if selected&&live_slots.len()==1&&boundary==BoundaryKind::Callable{
                            emit(Finding::CallableTransferCandidate,Some(*slot));
                        }
                    }
                    Exit::Panic=>emit(Finding::PanicCleanupUnknown,None),
                    Exit::Cancel=>emit(Finding::CancelCleanupUnknown,None),
                    Exit::Gap=>emit(Finding::Gap,None),
                }
            }
        }
    }
    let reachable_states=seen.iter().filter(|&&v|v).count();
    for (i,&v) in seen.iter().enumerate(){if v&&indegree[i]==0{q.push_back(i);}}
    let mut removed=0;
    while let Some(s)=q.pop_front(){
        removed+=1;
        for &next in &successors[s]{
            indegree[next]-=1;
            if indegree[next]==0{q.push_back(next);}
        }
    }
    let findings=witnesses.keys().map(|(f,_)|*f).collect();
    Ok(Report{findings,witnesses:witnesses.into_values().collect(),reachable_states,possible_cycle:removed!=reachable_states,
        complete:false,proof_available:false})
}

#[cfg(test)]
mod tests{
    use super::*;
    fn obligation(channel:RecoverableEvent,nominal:char)->Obligation{
        Obligation{channel,nominal:nominal.to_string().repeat(64)}
    }
    fn step(action:Action,targets:&[usize])->Node{Node::Step{action,targets:targets.to_vec()}}
    fn claim(slot:usize,o:&Obligation)->Action{Action::Claim{slot,channel:o.channel,nominal:o.nominal.clone()}}
    #[test]
    fn claim_is_not_discharge_and_other_origin_is_preserved(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let b=obligation(RecoverableEvent::Throw,'a');
        let g=[step(Action::Issue(0),&[1]),step(Action::Issue(1),&[2]),
            step(claim(0,&a),&[3,4]),Node::Exit(Exit::Return),
            step(Action::Discharge(0),&[5]),Node::Exit(Exit::Return)];
        let r=analyze(&[a,b],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::OutstandingAtReturn]));
        assert!(!r.complete&&!r.proof_available);
    }
    #[test]
    fn mismatches_and_reissue_do_not_create_false_success(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let b=obligation(RecoverableEvent::Raise,'a');
        let g=[step(Action::Issue(0),&[1,2]),step(claim(0,&b),&[3]),
            step(Action::Issue(0),&[3]),Node::Exit(Exit::Return)];
        let r=analyze(&[a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::Reissued,Finding::ClaimIdentityMismatch]));
    }
    #[test]
    fn explicit_discharge_and_boundary_transfer(){
        let a=obligation(RecoverableEvent::Err,'b');
        let g=[step(Action::Issue(0),&[1,3]),step(claim(0,&a),&[2]),
            step(Action::Discharge(0),&[4]),Node::Exit(Exit::Transfer(0)),Node::Exit(Exit::Return)];
        let open=analyze(&[a.clone()],&g,BoundaryKind::Callable).unwrap();
        assert_eq!(open.findings,BTreeSet::from([Finding::ReturnWithoutLive,Finding::CallableTransferCandidate]));
        let closed=analyze(&[a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(closed.findings,BTreeSet::from([Finding::ReturnWithoutLive,Finding::ClosedTransfer]));
    }
    #[test]
    fn unknown_cycles_and_malformed_unreachable_nodes(){
        let g=[step(Action::Pass,&[0,1]),Node::Exit(Exit::Cancel)];
        let r=analyze(&[],&g,BoundaryKind::Closed).unwrap();
        assert!(r.possible_cycle&&r.findings.contains(&Finding::CancelCleanupUnknown));
        assert!(analyze(&[],&[Node::Exit(Exit::Return),step(Action::Issue(0),&[0])],BoundaryKind::Closed).is_err());
    }
    #[test]
    fn distinct_live_slots_and_shortest_witnesses_are_preserved(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let b=a.clone();
        let g=[step(Action::Pass,&[1,2]),step(Action::Issue(0),&[3,4]),
            step(Action::Issue(1),&[3]),Node::Exit(Exit::Return),
            step(claim(0,&a),&[3])];
        let r=analyze(&[a.clone(),b.clone()],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::OutstandingAtReturn]));
        assert_eq!(r.witnesses.len(),2);
        for w in &r.witnesses{
            let slot=w.slot.unwrap();
            assert_eq!(w.nodes,Some(vec![0,slot+1,3]));
            assert_eq!(w.pending_slots,vec![slot]);
            assert!(w.claimed_slots.is_empty());
            assert_eq!(w.node_count,3);
        }
        let short=analyze_with_witness_budget(&[a,b],&g,BoundaryKind::Closed,2).unwrap();
        assert_eq!(short.findings,r.findings);
        assert_eq!(short.reachable_states,r.reachable_states);
        assert!(short.witnesses.iter().all(|w|w.nodes.is_none()&&w.node_count==3));
    }
    #[test]
    fn failing_action_and_transfer_keep_exact_responsibility(){
        let a=obligation(RecoverableEvent::Raise,'a');
        let g=[step(Action::Issue(0),&[1]),step(Action::Issue(1),&[2]),
            step(claim(0,&a),&[3,4]),Node::Exit(Exit::Transfer(0)),
            step(Action::Discharge(1),&[5]),Node::Exit(Exit::Return)];
        let r=analyze(&[a.clone(),a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::ClosedTransfer,
            Finding::OtherOutstandingAtTransfer,Finding::DischargeNotClaimed]));
        for w in r.witnesses{
            assert_eq!(w.pending_slots,vec![1]);
            assert_eq!(w.claimed_slots,vec![0]);
            assert_eq!(w.slot,Some(if w.finding==Finding::ClosedTransfer{0}else{1}));
        }
        assert!(analyze_with_witness_budget(&[],&[Node::Exit(Exit::Return)],BoundaryKind::Closed,0).is_err());
    }
    #[test]
    fn all_packed_states_preserve_nonselected_slots(){
        let inventory=vec![obligation(RecoverableEvent::Err,'b');4];
        for bits in 0..256 {for slot in 0..4{
            for action in [Action::Issue(slot),claim(slot,&inventory[slot]),Action::Discharge(slot)]{
                let expected=match (&action,state(bits,slot)){
                    (Action::Issue(_),State::Fresh)=>Some(State::Pending),
                    (Action::Claim{..},State::Pending)=>Some(State::Claimed),
                    (Action::Discharge(_),State::Claimed)=>Some(State::Discharged),
                    _=>None,
                };
                let got=advance(bits,&action,&inventory);
                assert_eq!(got.is_ok(),expected.is_some());
                if let (Ok(next),Some(s))=(got,expected){
                    assert_eq!(state(next,slot),s);
                    for other in 0..4{if other!=slot{assert_eq!(state(next,other),state(bits,other));}}
                }
            }
        }}
    }

    // Independent, unpacked one-slot product-graph oracle. Compute shortest
    // distances by repeated relaxation and nonempty cycles by transitive
    // closure, rather than reusing the implementation's BFS/Kahn routines.
    #[test]
    fn exhaustive_small_graph_trap_witnesses_match_relaxation_oracle() {
        let o = obligation(RecoverableEvent::Throw, 'a');
        let mut choices = Vec::new();
        for action in [
            Action::Pass,
            Action::Issue(0),
            Action::Trap(0),
            claim(0, &o),
            Action::Claim { slot: 0, channel: RecoverableEvent::Err, nominal: o.nominal.clone() },
            Action::Claim { slot: 0, channel: RecoverableEvent::Raise, nominal: o.nominal.clone() },
            Action::Discharge(0),
        ] {
            for mask in 1..8usize {
                let targets: Vec<usize> = (0..3).filter(|i| mask & (1 << i) != 0).collect();
                choices.push(step(action.clone(), &targets));
            }
        }
        choices.extend([Node::Exit(Exit::Return), Node::Exit(Exit::Transfer(0)), Node::Exit(Exit::Cancel)]);
        let mut configurations = 0;
        for first in &choices {
            for second in &choices {
                for terminal in [Exit::Return, Exit::ErrorResponse, Exit::Transfer(0), Exit::Panic, Exit::Cancel, Exit::Gap] {
                    let graph = [first.clone(), second.clone(), Node::Exit(terminal)];
                    for boundary in [BoundaryKind::Closed, BoundaryKind::Callable] {
                        configurations += 1;
                        // Independent state labels: 0 fresh, 1 pending, 2 claimed, 3 discharged;
                        // 4..7 carry conversion provenance. Converted fresh is unreachable.
                        // These tables do not invoke advance(), state(), set(), or live().
                        let mut edges = [[false; 24]; 24];
                        let mut events = vec![Vec::<(Finding, Option<usize>)>::new(); 24];
                        for (node, item) in graph.iter().enumerate() {
                            for label in 0..8 {
                                let id = node * 8 + label;
                                let phase = label % 4;
                                let provenance = label >= 4;
                                let channel_now = if provenance { RecoverableEvent::Err } else { RecoverableEvent::Throw };
                                let outstanding = phase == 1 || phase == 2;
                                match item {
                                    Node::Step { action, targets } => {
                                        let transition = match action {
                                            Action::Pass => Ok(label),
                                            Action::Trap(_) if phase != 1 => Err(Finding::TrapNotPending),
                                            Action::Trap(_) if channel_now != RecoverableEvent::Throw => Err(Finding::TrapWrongChannel),
                                            Action::Trap(_) => Ok(5),
                                            Action::Issue(_) if phase == 0 => Ok(label + 1),
                                            Action::Issue(_) => Err(Finding::Reissued),
                                            Action::Claim { .. } if phase != 1 => Err(Finding::ClaimNotPending),
                                            Action::Claim { channel, nominal, .. }
                                                if *channel != channel_now || nominal != &o.nominal =>
                                                Err(Finding::ClaimIdentityMismatch),
                                            Action::Claim { .. } => Ok(label + 1),
                                            Action::Discharge(_) if phase == 2 => Ok(label + 1),
                                            Action::Discharge(_) => Err(Finding::DischargeNotClaimed),
                                        };
                                        match transition {
                                            Ok(next) => for &target in targets {
                                                edges[id][target * 8 + next] = true;
                                            },
                                            Err(f) => events[id].push((f, Some(0))),
                                        }
                                    }
                                    Node::Exit(exit) => match exit {
                                        Exit::Return => events[id].push(if outstanding {
                                            (Finding::OutstandingAtReturn, Some(0))
                                        } else { (Finding::ReturnWithoutLive, None) }),
                                        Exit::ErrorResponse => events[id].push(if outstanding {
                                            (Finding::OutstandingAtResponse, Some(0))
                                        } else { (Finding::ResponseWithoutLive, None) }),
                                        Exit::Transfer(_) => {
                                            if !outstanding { events[id].push((Finding::TransferNotLive, Some(0))); }
                                            if boundary == BoundaryKind::Closed {
                                                events[id].push((Finding::ClosedTransfer, Some(0)));
                                            } else if outstanding {
                                                events[id].push((Finding::CallableTransferCandidate, Some(0)));
                                            }
                                        }
                                        Exit::Panic => events[id].push((Finding::PanicCleanupUnknown, None)),
                                        Exit::Cancel => events[id].push((Finding::CancelCleanupUnknown, None)),
                                        Exit::Gap => events[id].push((Finding::Gap, None)),
                                    },
                                }
                            }
                        }
                        let mut distance = [usize::MAX; 24];
                        distance[0] = 1;
                        for _ in 0..24 {
                            for a in 0..24 {
                                if distance[a] == usize::MAX { continue; }
                                for b in 0..24 {
                                    if edges[a][b] { distance[b] = distance[b].min(distance[a] + 1); }
                                }
                            }
                        }
                        let mut closure = edges;
                        for k in 0..24 {
                            for i in 0..24 {
                                if !closure[i][k] { continue; }
                                for j in 0..24 {
                                    if closure[k][j] { closure[i][j] = true; }
                                }
                            }
                        }
                        let mut expected = BTreeMap::<(Finding, Option<usize>), usize>::new();
                        for id in 0..24 {
                            if distance[id] == usize::MAX { continue; }
                            for &key in &events[id] {
                                expected.entry(key).and_modify(|n| *n = (*n).min(distance[id])).or_insert(distance[id]);
                            }
                        }
                        let report = analyze_with_witness_budget(std::slice::from_ref(&o), &graph, boundary, 128).unwrap();
                        assert_eq!(report.reachable_states, distance.iter().filter(|&&d| d != usize::MAX).count());
                        assert_eq!(report.possible_cycle, (0..24).any(|i| distance[i] != usize::MAX && closure[i][i]));
                        assert_eq!(report.findings, expected.keys().map(|(f, _)| *f).collect());
                        assert_eq!(report.witnesses.len(), expected.len());
                        for w in &report.witnesses {
                            assert_eq!(Some(&w.node_count), expected.get(&(w.finding, w.slot)));
                            let nodes = w.nodes.as_ref().unwrap();
                            assert_eq!(nodes.len(), w.node_count);
                            assert_eq!(nodes.first(), Some(&0));
                            assert_eq!(nodes.last(), Some(&w.node));
                            // Replay the reported node sequence through the oracle.
                            let mut id = 0;
                            for &node in &nodes[1..] {
                                let candidates: Vec<_> = (0..8).map(|s| node * 8 + s)
                                    .filter(|&next| edges[id][next]).collect();
                                assert_eq!(candidates.len(), 1);
                                id = candidates[0];
                            }
                            assert!(events[id].contains(&(w.finding, w.slot)));
                            assert_eq!(w.pending_slots, if id % 4 == 1 { vec![0] } else { vec![] });
                            assert_eq!(w.claimed_slots, if id % 4 == 2 { vec![0] } else { vec![] });
                            assert_eq!(w.converted_slots, if id % 8 >= 4 { vec![0] } else { vec![] });
                        }
                        assert!(!report.complete && !report.proof_available);
                    }
                }
            }
        }
        assert_eq!(configurations, 52 * 52 * 6 * 2);
    }

    #[test]
    fn trap_preserves_pending_identity_and_requires_err_claim() {
        let a=obligation(RecoverableEvent::Throw,'a');
        let g=[step(Action::Issue(0),&[1]),step(Action::Trap(0),&[2,3,4,5]),
            Node::Exit(Exit::Return),step(claim(0,&a),&[6]),
            step(Action::Claim{slot:0,channel:RecoverableEvent::Err,nominal:a.nominal.clone()},&[7]),
            step(Action::Trap(0),&[6]),Node::Exit(Exit::Gap),
            step(Action::Discharge(0),&[8]),Node::Exit(Exit::Return)];
        let r=analyze(&[a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::OutstandingAtReturn,
            Finding::ClaimIdentityMismatch,Finding::TrapWrongChannel,Finding::ReturnWithoutLive]));
        for w in &r.witnesses{
            assert_eq!(w.converted_slots,vec![0]);
            if w.finding!=Finding::ReturnWithoutLive{assert_eq!(w.pending_slots,vec![0]);}
        }
    }

    #[test]
    fn trap_cannot_convert_raise_err_fresh_or_claimed() {
        for channel in [RecoverableEvent::Raise,RecoverableEvent::Err]{
            let a=obligation(channel,'a');
            let g=[step(Action::Issue(0),&[1]),step(Action::Trap(0),&[2]),Node::Exit(Exit::Return)];
            assert_eq!(analyze(&[a],&g,BoundaryKind::Closed).unwrap().findings,
                BTreeSet::from([Finding::TrapWrongChannel]));
        }
        let a=obligation(RecoverableEvent::Throw,'a');
        let g=[step(Action::Pass,&[1,2]),step(Action::Trap(0),&[4]),
            step(Action::Issue(0),&[3]),step(claim(0,&a),&[1]),Node::Exit(Exit::Return)];
        let r=analyze(&[a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::TrapNotPending]));
        assert!(r.witnesses[0].converted_slots.is_empty());
    }

    #[test]
    fn trap_does_not_discharge_another_origin_or_permit_closed_transfer(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let g=[step(Action::Issue(0),&[1]),step(Action::Issue(1),&[2]),
            step(Action::Trap(0),&[3]),Node::Exit(Exit::Transfer(0))];
        let r=analyze(&[a.clone(),a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::ClosedTransfer,Finding::OtherOutstandingAtTransfer]));
        for w in &r.witnesses{assert_eq!(w.pending_slots,vec![0,1]);assert_eq!(w.converted_slots,vec![0]);}
    }

    #[test]
    fn trap_product_budget_rejects_before_exploration(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let mut g=vec![Node::Exit(Exit::Return);65];
        g[64]=step(Action::Trap(0),&[0]);
        assert!(analyze(&vec![a;4],&g,BoundaryKind::Closed).is_err());
    }

}
