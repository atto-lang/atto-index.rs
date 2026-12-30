//! Bounded single-invocation error-obligation reference, not a proof or producer.
//! Exact nominal equality here is a restricted model, not Atto catch semantics.
use crate::error_flow_reference::{BoundaryKind, RecoverableEvent};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[path = "supervisor_handoff_v1.rs"]
mod supervisor_handoff_v1;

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
    Claim {
        slot: usize,
        channel: RecoverableEvent,
        nominal: String,
    },
    Discharge(usize),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Return,
    ErrorResponse,
    Transfer(usize),
    Panic,
    Cancel,
    Gap,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Step { action: Action, targets: Vec<usize> },
    Exit(Exit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    Fresh = 0,
    Pending = 1,
    Claimed = 2,
    Discharged = 3,
}
fn state(bits: usize, slot: usize) -> State {
    match (bits >> (slot * 2)) & 3 {
        0 => State::Fresh,
        1 => State::Pending,
        2 => State::Claimed,
        _ => State::Discharged,
    }
}
fn set(bits: usize, slot: usize, next: State) -> usize {
    (bits & !(3 << (slot * 2))) | ((next as usize) << (slot * 2))
}
// Conversion provenance is separate from the original nominal identity and state.
fn converted(bits: usize, slots: usize, slot: usize) -> bool {
    bits & (1usize << (2 * slots + slot)) != 0
}
fn effective_channel(bits: usize, inventory: &[Obligation], slot: usize) -> RecoverableEvent {
    if converted(bits, inventory.len(), slot) {
        RecoverableEvent::Err
    } else {
        inventory[slot].channel
    }
}
fn live(s: State) -> bool {
    matches!(s, State::Pending | State::Claimed)
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finding {
    Reissued,
    ClaimNotPending,
    ClaimIdentityMismatch,
    DischargeNotClaimed,
    TrapNotPending,
    TrapWrongChannel,
    OutstandingAtReturn,
    OutstandingAtResponse,
    TransferNotLive,
    ClosedTransfer,
    OtherOutstandingAtTransfer,
    PanicCleanupUnknown,
    CancelCleanupUnknown,
    Gap,
    /// Candidate terminal only; never a verified proof of successful handling.
    ReturnWithoutLive,
    ResponseWithoutLive,
    CallableTransferCandidate,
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

fn advance(bits: usize, action: &Action, inventory: &[Obligation]) -> Result<usize, Finding> {
    match action {
        Action::Pass => Ok(bits),
        Action::Issue(slot) => {
            if state(bits, *slot) == State::Fresh {
                Ok(set(bits, *slot, State::Pending))
            } else {
                Err(Finding::Reissued)
            }
        }
        Action::Trap(slot) => {
            if state(bits, *slot) != State::Pending {
                return Err(Finding::TrapNotPending);
            }
            if effective_channel(bits, inventory, *slot) != RecoverableEvent::Throw {
                return Err(Finding::TrapWrongChannel);
            }
            Ok(bits | (1usize << (2 * inventory.len() + *slot)))
        }
        Action::Claim {
            slot,
            channel,
            nominal,
        } => {
            if state(bits, *slot) != State::Pending {
                return Err(Finding::ClaimNotPending);
            }
            let expected = &inventory[*slot];
            if effective_channel(bits, inventory, *slot) != *channel || expected.nominal != *nominal
            {
                return Err(Finding::ClaimIdentityMismatch);
            }
            Ok(set(bits, *slot, State::Claimed))
        }
        Action::Discharge(slot) => {
            if state(bits, *slot) == State::Claimed {
                Ok(set(bits, *slot, State::Discharged))
            } else {
                Err(Finding::DischargeNotClaimed)
            }
        }
    }
}

/// Local structural occurrence identity. The owner is retained by every token,
/// so even a destroyed ledger cannot have its identity reused while a token lives.
/// Not a serialized ID, authenticated handler receipt, or cross-thread authority.
pub mod occurrence {
    use super::supervisor_handoff_v1 as transfer;
    pub use super::supervisor_handoff_v1::{
        Claim as HandoffClaim, Refusal as HandoffRefusal, Rejected as HandoffRejected,
    };
    use super::{
        advance, digest, effective_channel, live, state, Action, Obligation, RecoverableEvent,
        State, MAX_SLOTS,
    };
    use std::sync::Arc;

    #[derive(Clone, Debug)]
    pub struct Token {
        owner: Arc<()>,
        slot: usize,
        sequence: u64,
    }
    impl Token {
        pub fn slot(&self) -> usize {
            self.slot
        }
        pub fn sequence(&self) -> u64 {
            self.sequence
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Refusal {
        InvalidPath,
        InvalidPrimary,
        PrimaryNotLive,
        InvalidOrigin,
        Capacity,
        SequenceExhausted,
        Sealed,
    }

    /// Unadmitted origin returned to the producer, not silently consumed.
    /// This is not an accepted claim or a runtime fallback receipt.
    #[must_use]
    #[derive(Debug)]
    pub struct Unadmitted {
        pub reason: Refusal,
        pub origin: Obligation,
    }

    /// A contained origin remains unresolved. No new allocation or new sequence
    /// is needed to move the already-owned origin into this embedded cell.
    #[derive(Debug)]
    pub struct Contained {
        reason: Refusal,
        origin: Obligation,
        primary: Option<Token>,
    }
    impl Contained {
        pub fn reason(&self) -> Refusal {
            self.reason
        }
        pub fn origin(&self) -> &Obligation {
            &self.origin
        }
        pub fn primary(&self) -> Option<&Token> {
            self.primary.as_ref()
        }
    }

    /// Terminal containment is distinct from ordinary admission.
    #[must_use]
    #[derive(Debug)]
    pub enum Admission {
        Accepted(Token),
        Contained,
        Unadmitted(Unadmitted),
    }

    struct Entry {
        sequence: u64,
        origin: Obligation,
        bits: usize,
        primary: Option<Token>,
    }

    /// Reuse the existing one-slot transition rules, not an alternate checker.
    /// Bounded live storage; retired tokens cannot revive or discharge new errors.
    /// Single mutable owner; Arc identity enables moving the frozen ledger across threads.
    pub struct Ledger {
        owner: Arc<()>,
        path: String,
        slots: [Option<Entry>; MAX_SLOTS],
        capacity: usize,
        limit: u64,
        issued: u64,
        emergency: Option<Contained>,
        handoff_bound: bool,
    }
    /// Host-owned unique publisher bound to the originating ledger identity.
    pub struct SupervisorPublisher {
        owner: Arc<()>,
        sender: transfer::Publisher<Ledger>,
    }
    pub type SupervisorReceiver = transfer::Receiver<Ledger>;
    impl SupervisorPublisher {
        /// Moves the entire sealed ledger, including original heap-backed strings.
        /// Failed publication gives the caller back the identical owned ledger.
        // The error intentionally returns the owned ledger so the caller can
        // retry or drop it; boxing would hide that ownership contract.
        #[allow(clippy::result_large_err)]
        pub fn offer(&mut self, ledger: Ledger) -> Result<(), HandoffRejected<Ledger>> {
            if !Arc::ptr_eq(&self.owner, &ledger.owner) {
                return Err(HandoffRejected {
                    reason: HandoffRefusal::WrongOwner,
                    value: ledger,
                });
            }
            if !ledger.sealed() {
                return Err(HandoffRejected {
                    reason: HandoffRefusal::NotSealed,
                    value: ledger,
                });
            }
            self.sender.offer(ledger)
        }

        /// Cancel an offered transfer, returning the identical sealed ledger.
        /// The caller must retain responsibility and arrange a new valid
        /// disposition; cancellation does not unseal or discharge any error.
        /// It is terminal: later claims and offers report AlreadyClaimed.
        pub fn cancel(&mut self) -> HandoffClaim<Ledger> {
            self.sender.cancel()
        }
    }
    impl Ledger {
        /// Bind exactly once during actor setup, before admission. Receiver
        /// possession is a capability, not supervisor authentication.
        pub fn bind_supervisor(&mut self) -> Option<(SupervisorPublisher, SupervisorReceiver)> {
            if self.issued != 0 || self.sealed() || self.handoff_bound {
                return None;
            }
            let (sender, receiver) = transfer::channel();
            self.handoff_bound = true;
            Some((
                SupervisorPublisher {
                    owner: Arc::clone(&self.owner),
                    sender,
                },
                receiver,
            ))
        }
        pub fn retained_responsibility(&self) -> usize {
            self.outstanding() + if self.sealed() { 1 } else { 0 }
        }
        pub fn new(path: String, capacity: usize, limit: u64) -> Result<Self, &'static str> {
            if !digest(&path)
                || !(1..=MAX_SLOTS).contains(&capacity)
                || limit == 0
                || limit > i64::MAX as u64
            {
                return Err("invalid occurrence ledger bounds");
            }
            Ok(Self {
                owner: Arc::new(()),
                path,
                slots: std::array::from_fn(|_| None),
                capacity,
                limit,
                issued: 0,
                emergency: None,
                handoff_bound: false,
            })
        }

        pub fn issued(&self) -> u64 {
            self.issued
        }
        pub fn sealed(&self) -> bool {
            self.emergency.is_some()
        }
        pub fn contained(&self) -> Option<&Contained> {
            self.emergency.as_ref()
        }
        pub fn outstanding(&self) -> usize {
            self.slots
                .iter()
                .flatten()
                .filter(|e| live(state(e.bits, 0)))
                .count()
        }
        pub fn issue(&mut self, path: &str, origin: Obligation) -> Option<Token> {
            self.try_issue(path, origin).ok()
        }
        /// Preferred admission interface: rejected origin stays with caller.
        pub fn try_issue(&mut self, path: &str, origin: Obligation) -> Result<Token, Unadmitted> {
            self.issue_inner(path, origin, None)
        }
        /// Opt-in terminal containment for logical exhaustion. Rust global allocator
        /// OOM may abort; this API makes no claim to intercept allocator failure.
        /// Moves an existing origin, never clones its String.
        pub fn admit_or_contain(&mut self, path: &str, origin: Obligation) -> Admission {
            let result = self.try_issue(path, origin);
            self.finish_admission(result, None)
        }
        pub fn admit_cleanup_or_contain(
            &mut self,
            path: &str,
            primary: &Token,
            origin: Obligation,
        ) -> Admission {
            let result = self.issue_cleanup(path, primary, origin);
            self.finish_admission(result, Some(primary))
        }
        fn finish_admission(
            &mut self,
            result: Result<Token, Unadmitted>,
            primary: Option<&Token>,
        ) -> Admission {
            match result {
                Ok(token) => Admission::Accepted(token),
                Err(denied)
                    if matches!(
                        denied.reason,
                        Refusal::Capacity | Refusal::SequenceExhausted
                    ) && !self.sealed() =>
                {
                    self.emergency = Some(Contained {
                        reason: denied.reason,
                        origin: denied.origin,
                        primary: primary.cloned(),
                    });
                    Admission::Contained
                }
                Err(denied) => Admission::Unadmitted(denied),
            }
        }
        /// A secondary failure adds a distinct live claim linked to a live primary.
        /// A refusal preserves the original primary and returns the secondary origin.
        pub fn issue_cleanup(
            &mut self,
            path: &str,
            primary: &Token,
            origin: Obligation,
        ) -> Result<Token, Unadmitted> {
            if self.sealed() {
                return Err(Unadmitted {
                    reason: Refusal::Sealed,
                    origin,
                });
            }
            if self.path != path {
                return Err(Unadmitted {
                    reason: Refusal::InvalidPath,
                    origin,
                });
            }
            let Some(slot) = self.resolve(path, primary) else {
                return Err(Unadmitted {
                    reason: Refusal::InvalidPrimary,
                    origin,
                });
            };
            let Some(entry) = self.slots[slot].as_ref() else {
                return Err(Unadmitted {
                    reason: Refusal::InvalidPrimary,
                    origin,
                });
            };
            if !live(state(entry.bits, 0)) {
                return Err(Unadmitted {
                    reason: Refusal::PrimaryNotLive,
                    origin,
                });
            }
            self.issue_inner(path, origin, Some(primary.clone()))
        }
        fn issue_inner(
            &mut self,
            path: &str,
            origin: Obligation,
            primary: Option<Token>,
        ) -> Result<Token, Unadmitted> {
            if self.sealed() {
                return Err(Unadmitted {
                    reason: Refusal::Sealed,
                    origin,
                });
            }
            if self.path != path {
                return Err(Unadmitted {
                    reason: Refusal::InvalidPath,
                    origin,
                });
            }
            if !digest(&origin.nominal) {
                return Err(Unadmitted {
                    reason: Refusal::InvalidOrigin,
                    origin,
                });
            }
            if self.issued == self.limit {
                return Err(Unadmitted {
                    reason: Refusal::SequenceExhausted,
                    origin,
                });
            }
            let Some(slot) = self.slots[..self.capacity].iter().position(Option::is_none) else {
                return Err(Unadmitted {
                    reason: Refusal::Capacity,
                    origin,
                });
            };
            let Some(sequence) = self.issued.checked_add(1) else {
                return Err(Unadmitted {
                    reason: Refusal::SequenceExhausted,
                    origin,
                });
            };
            let Ok(bits) = advance(0, &Action::Issue(0), std::slice::from_ref(&origin)) else {
                return Err(Unadmitted {
                    reason: Refusal::InvalidOrigin,
                    origin,
                });
            };
            let token = Token {
                owner: Arc::clone(&self.owner),
                slot,
                sequence,
            };
            self.slots[slot] = Some(Entry {
                sequence,
                origin,
                bits,
                primary,
            });
            self.issued = sequence;
            Ok(token)
        }
        pub fn primary(&self, path: &str, token: &Token) -> Option<Token> {
            self.slots[self.resolve(path, token)?]
                .as_ref()?
                .primary
                .clone()
        }
        pub fn origin(&self, path: &str, token: &Token) -> Option<&Obligation> {
            Some(&self.slots[self.resolve(path, token)?].as_ref()?.origin)
        }
        fn resolve(&self, path: &str, token: &Token) -> Option<usize> {
            if self.path != path
                || !Arc::ptr_eq(&self.owner, &token.owner)
                || token.slot >= self.capacity
            {
                return None;
            }
            let e = self.slots[token.slot].as_ref()?;
            (e.sequence == token.sequence).then_some(token.slot)
        }
        pub fn effective_channel(&self, path: &str, token: &Token) -> Option<RecoverableEvent> {
            let e = self.slots[self.resolve(path, token)?].as_ref()?;
            Some(effective_channel(
                e.bits,
                std::slice::from_ref(&e.origin),
                0,
            ))
        }
        fn apply(&mut self, path: &str, token: &Token, action: Action) -> bool {
            if self.sealed() {
                return false;
            }
            let Some(slot) = self.resolve(path, token) else {
                return false;
            };
            let Some(e) = self.slots[slot].as_mut() else {
                return false;
            };
            let Ok(next) = advance(e.bits, &action, std::slice::from_ref(&e.origin)) else {
                return false;
            };
            e.bits = next;
            true
        }
        pub fn trap(&mut self, path: &str, token: &Token) -> bool {
            self.apply(path, token, Action::Trap(0))
        }
        /// A restricted exact nominal match only. Not evidence of actual handler selection.
        pub fn claim(
            &mut self,
            path: &str,
            token: &Token,
            channel: RecoverableEvent,
            nominal: String,
        ) -> bool {
            self.apply(
                path,
                token,
                Action::Claim {
                    slot: 0,
                    channel,
                    nominal,
                },
            )
        }
        /// Separate modeled disposition; not a proof that recovery actually ran.
        pub fn discharge(&mut self, path: &str, token: &Token) -> bool {
            self.apply(path, token, Action::Discharge(0))
        }
        pub fn retire(&mut self, path: &str, token: &Token) -> bool {
            if self.sealed() {
                return false;
            }
            let Some(slot) = self.resolve(path, token) else {
                return false;
            };
            if self.slots[slot].as_ref().map(|e| state(e.bits, 0)) != Some(State::Discharged) {
                return false;
            }
            if self.slots.iter().flatten().any(|entry| {
                entry.primary.as_ref().is_some_and(|p| {
                    Arc::ptr_eq(&p.owner, &token.owner)
                        && p.slot == token.slot
                        && p.sequence == token.sequence
                })
            }) {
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
            Obligation {
                channel: RecoverableEvent::Throw,
                nominal: "a".repeat(64),
            }
        }
        #[test]
        fn repeated_occurrence_and_sibling_conservation() {
            let path = "b".repeat(64);
            let stale = "c".repeat(64);
            let mut ledger = Ledger::new(path.clone(), 2, 10002).unwrap();
            let anchor = ledger.issue(&path, origin()).unwrap();
            let mut other = Ledger::new(path.clone(), 2, 1).unwrap();
            let foreign = other.issue(&path, origin()).unwrap();
            assert_eq!(
                (foreign.slot(), foreign.sequence()),
                (anchor.slot(), anchor.sequence())
            );
            drop(other);
            assert!(!ledger.trap(&path, &foreign));
            assert!(!ledger.retire(&path, &anchor));
            let mut old: Option<Token> = None;
            for i in 0..10000 {
                let t = ledger.issue(&path, origin()).unwrap();
                assert_eq!(t.sequence(), i + 2);
                assert_ne!(t.slot(), anchor.slot());
                assert!(ledger.issue(&path, origin()).is_none());
                assert_eq!(ledger.issued(), i + 2);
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
                assert_eq!(
                    ledger.effective_channel(&path, &t),
                    Some(RecoverableEvent::Err)
                );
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
                assert_eq!(
                    ledger.effective_channel(&path, &anchor),
                    Some(RecoverableEvent::Throw)
                );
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
        fn cleanup_preserves_primary_and_returns_unadmitted_origin() {
            let path = "b".repeat(64);
            let stale = "c".repeat(64);
            let mut cases = 0;
            for primary_channel in [
                RecoverableEvent::Throw,
                RecoverableEvent::Raise,
                RecoverableEvent::Err,
            ] {
                for secondary_channel in [
                    RecoverableEvent::Throw,
                    RecoverableEvent::Raise,
                    RecoverableEvent::Err,
                ] {
                    for convert in [false, true] {
                        if convert && primary_channel != RecoverableEvent::Throw {
                            continue;
                        }
                        for claimed in [false, true] {
                            for _ in 0..100 {
                                let original = Obligation {
                                    channel: primary_channel,
                                    nominal: "a".repeat(64),
                                };
                                let secondary = Obligation {
                                    channel: secondary_channel,
                                    nominal: "d".repeat(64),
                                };
                                let mut l = Ledger::new(path.clone(), 3, 4).unwrap();
                                let primary = l.try_issue(&path, original.clone()).unwrap();
                                let mut foreign = Ledger::new(path.clone(), 3, 1).unwrap();
                                let other = foreign.try_issue(&path, original.clone()).unwrap();
                                let e = l
                                    .issue_cleanup(&path, &other, secondary.clone())
                                    .unwrap_err();
                                assert_eq!(e.reason, Refusal::InvalidPrimary);
                                assert_eq!(e.origin, secondary);
                                let e = l
                                    .issue_cleanup(&stale, &primary, secondary.clone())
                                    .unwrap_err();
                                assert_eq!(e.reason, Refusal::InvalidPath);
                                assert_eq!(e.origin, secondary);
                                if convert {
                                    assert!(l.trap(&path, &primary));
                                }
                                let effective = if convert {
                                    RecoverableEvent::Err
                                } else {
                                    primary_channel
                                };
                                if claimed {
                                    assert!(l.claim(
                                        &path,
                                        &primary,
                                        effective,
                                        original.nominal.clone()
                                    ));
                                }
                                let child =
                                    l.issue_cleanup(&path, &primary, secondary.clone()).unwrap();
                                assert_eq!(
                                    l.primary(&path, &child).unwrap().sequence(),
                                    primary.sequence()
                                );
                                assert_eq!(l.origin(&path, &primary), Some(&original));
                                assert_eq!(l.origin(&path, &child), Some(&secondary));
                                assert_eq!(l.effective_channel(&path, &primary), Some(effective));
                                let nested =
                                    l.issue_cleanup(&path, &child, secondary.clone()).unwrap();
                                assert_eq!(
                                    l.primary(&path, &nested).unwrap().sequence(),
                                    child.sequence()
                                );
                                let e = l
                                    .issue_cleanup(&path, &primary, secondary.clone())
                                    .unwrap_err();
                                assert_eq!(e.reason, Refusal::Capacity);
                                assert_eq!(e.origin, secondary);
                                assert_eq!(l.issued(), 3);
                                assert_eq!(l.outstanding(), 3);
                                if !claimed {
                                    assert!(l.claim(
                                        &path,
                                        &primary,
                                        effective,
                                        original.nominal.clone()
                                    ));
                                }
                                assert!(l.discharge(&path, &primary));
                                assert_eq!(l.outstanding(), 2);
                                assert!(!l.retire(&path, &primary));
                                assert!(l.claim(
                                    &path,
                                    &child,
                                    secondary_channel,
                                    secondary.nominal.clone()
                                ));
                                assert!(l.discharge(&path, &child));
                                assert!(!l.retire(&path, &child));
                                assert!(l.claim(
                                    &path,
                                    &nested,
                                    secondary_channel,
                                    secondary.nominal.clone()
                                ));
                                assert!(l.discharge(&path, &nested));
                                assert_eq!(l.outstanding(), 0);
                                assert!(l.retire(&path, &nested));
                                // Free capacity and unused sequence: isolate the liveness guard.
                                for discharged in [&primary, &child] {
                                    let e = l
                                        .issue_cleanup(&path, discharged, secondary.clone())
                                        .unwrap_err();
                                    assert_eq!(e.reason, Refusal::PrimaryNotLive);
                                    assert_eq!(e.origin, secondary);
                                    assert_eq!(l.issued(), 3);
                                }
                                assert!(l.retire(&path, &child));
                                assert!(l.retire(&path, &primary));
                                let next = l.try_issue(&path, original.clone()).unwrap();
                                assert_eq!(next.slot(), primary.slot());
                                assert_eq!(next.sequence(), 4);
                                let e = l
                                    .issue_cleanup(&path, &primary, secondary.clone())
                                    .unwrap_err();
                                assert_eq!(e.reason, Refusal::InvalidPrimary);
                                assert_eq!(e.origin, secondary);
                                let e = l
                                    .issue_cleanup(&path, &next, secondary.clone())
                                    .unwrap_err();
                                assert_eq!(e.reason, Refusal::SequenceExhausted);
                                assert_eq!(e.origin, secondary);
                                assert_eq!(l.issued(), 4);
                                assert_eq!(l.outstanding(), 1);
                                assert_eq!(l.origin(&path, &next), Some(&original));
                                assert!(l.primary(&path, &next).is_none());
                                cases += 1;
                            }
                        }
                    }
                }
            }
            assert_eq!(cases, 2400);
        }

        #[test]
        fn emergency_containment_seals_without_consuming_later_offers() {
            let path = "b".repeat(64);
            let mut cases = 0;
            for primary_channel in [
                RecoverableEvent::Throw,
                RecoverableEvent::Raise,
                RecoverableEvent::Err,
            ] {
                for secondary_channel in [
                    RecoverableEvent::Throw,
                    RecoverableEvent::Raise,
                    RecoverableEvent::Err,
                ] {
                    for cleanup in [false, true] {
                        for sequence_exhausted in [false, true] {
                            for _ in 0..100 {
                                let original = Obligation {
                                    channel: primary_channel,
                                    nominal: "a".repeat(64),
                                };
                                let secondary = Obligation {
                                    channel: secondary_channel,
                                    nominal: "d".repeat(64),
                                };
                                let mut l = if sequence_exhausted {
                                    Ledger::new(path.clone(), 2, 1).unwrap()
                                } else {
                                    Ledger::new(path.clone(), 1, 2).unwrap()
                                };
                                let p = l.try_issue(&path, original.clone()).unwrap();
                                let offered = secondary.clone();
                                let allocation = offered.nominal.as_ptr();
                                let outcome = if cleanup {
                                    l.admit_cleanup_or_contain(&path, &p, offered)
                                } else {
                                    l.admit_or_contain(&path, offered)
                                };
                                assert!(matches!(outcome, Admission::Contained));
                                assert!(l.sealed());
                                let expected = if sequence_exhausted {
                                    Refusal::SequenceExhausted
                                } else {
                                    Refusal::Capacity
                                };
                                let held = l.contained().unwrap();
                                assert_eq!(held.reason(), expected);
                                assert_eq!(held.origin(), &secondary);
                                assert_eq!(held.origin().nominal.as_ptr(), allocation);
                                assert_eq!(
                                    held.primary().map(Token::sequence),
                                    if cleanup { Some(p.sequence()) } else { None }
                                );
                                let later = Obligation {
                                    channel: RecoverableEvent::Err,
                                    nominal: "e".repeat(64),
                                };
                                let ptr = later.nominal.as_ptr();
                                let result = l.admit_cleanup_or_contain(&path, &p, later);
                                let Admission::Unadmitted(rejected) = result else {
                                    panic!("second offer swallowed");
                                };
                                assert_eq!(rejected.reason, Refusal::Sealed);
                                assert_eq!(rejected.origin.nominal.as_ptr(), ptr);
                                assert_eq!(rejected.origin.nominal, "e".repeat(64));
                                assert_eq!(
                                    l.try_issue(&path, secondary.clone()).unwrap_err().reason,
                                    Refusal::Sealed
                                );
                                assert_eq!(
                                    l.issue_cleanup(&path, &p, secondary.clone())
                                        .unwrap_err()
                                        .reason,
                                    Refusal::Sealed
                                );
                                assert!(!l.trap(&path, &p));
                                assert!(!l.claim(
                                    &path,
                                    &p,
                                    primary_channel,
                                    original.nominal.clone()
                                ));
                                assert!(!l.discharge(&path, &p));
                                assert!(!l.retire(&path, &p));
                                assert_eq!(l.origin(&path, &p), Some(&original));
                                assert_eq!(l.effective_channel(&path, &p), Some(primary_channel));
                                assert_eq!(l.issued(), 1);
                                assert_eq!(l.outstanding(), 1);
                                assert_eq!(
                                    l.contained().unwrap().origin().nominal.as_ptr(),
                                    allocation
                                );
                                cases += 1;
                            }
                        }
                    }
                }
            }
            assert_eq!(cases, 3600);
        }

        #[test]
        fn invalid_offers_and_normal_admission_do_not_seal() {
            let path = "b".repeat(64);
            let mut l = Ledger::new(path.clone(), 2, 3).unwrap();
            assert!(matches!(
                l.admit_or_contain("wrong", origin()),
                Admission::Unadmitted(_)
            ));
            assert!(!l.sealed());
            let Admission::Accepted(p) = l.admit_or_contain(&path, origin()) else {
                panic!("normal admission rejected");
            };
            let mut foreign = Ledger::new(path.clone(), 2, 3).unwrap();
            let f = foreign.try_issue(&path, origin()).unwrap();
            assert!(matches!(
                l.admit_cleanup_or_contain(&path, &f, origin()),
                Admission::Unadmitted(_)
            ));
            assert!(!l.sealed());
            let Admission::Accepted(c) = l.admit_cleanup_or_contain(&path, &p, origin()) else {
                panic!("normal cleanup rejected");
            };
            assert_eq!(l.primary(&path, &c).unwrap().sequence(), p.sequence());
            assert_eq!(l.outstanding(), 2);
            assert!(!l.sealed());
        }

        #[test]
        fn sealed_handoff_moves_owned_ledger_and_preserves_identity() {
            let path = "b".repeat(64);
            let mut l = Ledger::new(path.clone(), 1, 2).unwrap();
            let (mut publisher, receiver) = l.bind_supervisor().unwrap();
            assert!(l.bind_supervisor().is_none());
            assert!(matches!(receiver.claim(), HandoffClaim::Empty));
            let mut foreign = Ledger::new(path.clone(), 1, 2).unwrap();
            let foreign_primary = foreign.try_issue(&path, origin()).unwrap();
            assert!(matches!(
                foreign.admit_cleanup_or_contain(&path, &foreign_primary, origin()),
                Admission::Contained
            ));
            let rejected = match publisher.offer(foreign) {
                Err(rejected) => rejected,
                Ok(()) => panic!("foreign ledger admitted"),
            };
            assert_eq!(rejected.reason, HandoffRefusal::WrongOwner);
            assert_eq!(rejected.value.retained_responsibility(), 2);
            let rejected = match publisher.offer(l) {
                Err(rejected) => rejected,
                Ok(()) => panic!("unsealed ledger admitted"),
            };
            assert_eq!(rejected.reason, HandoffRefusal::NotSealed);
            l = rejected.value;
            let primary = l.try_issue(&path, origin()).unwrap();
            let secondary = Obligation {
                channel: RecoverableEvent::Err,
                nominal: "d".repeat(64),
            };
            let original_ptr = secondary.nominal.as_ptr() as usize;
            assert!(matches!(
                l.admit_cleanup_or_contain(&path, &primary, secondary),
                Admission::Contained
            ));
            assert_eq!(l.retained_responsibility(), 2);
            assert!(publisher.offer(l).is_ok());
            drop(publisher);
            let received = std::thread::spawn(move || {
                let HandoffClaim::Acquired(mut held) = receiver.claim() else {
                    panic!("missing ledger");
                };
                assert!(matches!(receiver.claim(), HandoffClaim::AlreadyClaimed));
                assert_eq!(held.retained_responsibility(), 2);
                assert_eq!(
                    held.contained().unwrap().origin().nominal.as_ptr() as usize,
                    original_ptr
                );
                assert_eq!(
                    held.contained().unwrap().primary().unwrap().sequence(),
                    primary.sequence()
                );
                assert_eq!(held.origin(&path, &primary), Some(&origin()));
                assert!(!held.retire(&path, &primary));
                held
            })
            .join()
            .unwrap();
            assert!(received.sealed());
        }

        #[test]
        fn cancel_returns_original_sealed_ledger_without_discharge() {
            let path = "b".repeat(64);
            let mut l = Ledger::new(path.clone(), 1, 2).unwrap();
            let (mut publisher, receiver) = l.bind_supervisor().unwrap();
            assert!(matches!(publisher.cancel(), HandoffClaim::Empty));
            let primary = l.try_issue(&path, origin()).unwrap();
            let secondary = Obligation {
                channel: RecoverableEvent::Err,
                nominal: "d".repeat(64),
            };
            let ptr = secondary.nominal.as_ptr();
            assert!(matches!(
                l.admit_cleanup_or_contain(&path, &primary, secondary),
                Admission::Contained
            ));
            assert!(publisher.offer(l).is_ok());
            let HandoffClaim::Acquired(mut held) = publisher.cancel() else {
                panic!("missing cancelled ledger");
            };
            assert!(held.sealed());
            assert_eq!(held.retained_responsibility(), 2);
            assert_eq!(held.contained().unwrap().origin().nominal.as_ptr(), ptr);
            assert_eq!(
                held.contained().unwrap().primary().unwrap().sequence(),
                primary.sequence()
            );
            assert!(!held.retire(&path, &primary));
            assert!(matches!(publisher.cancel(), HandoffClaim::AlreadyClaimed));
            assert!(matches!(receiver.claim(), HandoffClaim::AlreadyClaimed));
            let refused = match publisher.offer(held) {
                Err(refused) => refused,
                Ok(()) => panic!("terminal channel reopened"),
            };
            assert_eq!(refused.reason, HandoffRefusal::AlreadyClaimed);
            assert_eq!(refused.value.retained_responsibility(), 2);
        }

        #[test]
        fn malformed_origin_and_bounds_do_not_issue() {
            let p = "b".repeat(64);
            assert!(Ledger::new(p.clone(), 0, 1).is_err());
            assert!(Ledger::new(p.clone(), MAX_SLOTS + 1, 1).is_err());
            assert!(Ledger::new(p.clone(), 1, 0).is_err());
            assert!(Ledger::new(p.clone(), 1, (i64::MAX as u64) + 1).is_err());
            let mut ledger = Ledger::new(p.clone(), 1, 1).unwrap();
            let bad = Obligation {
                channel: RecoverableEvent::Err,
                nominal: "bad".into(),
            };
            assert!(ledger.issue(&p, bad).is_none());
            assert_eq!(ledger.issued(), 0);
            assert_eq!(ledger.outstanding(), 0);
            assert!(ledger.issue(&p, origin()).is_some());
        }
    }
}

/// Search context shared by every witness recorded during one analysis.
struct RecordContext<'a> {
    s: usize,
    width: usize,
    slots: usize,
    predecessor: &'a [Option<usize>],
    max_nodes: usize,
}

fn record(
    witnesses: &mut BTreeMap<(Finding, Option<usize>), FindingWitness>,
    finding: Finding,
    slot: Option<usize>,
    ctx: &RecordContext,
) {
    if witnesses.contains_key(&(finding, slot)) {
        return;
    }
    let bits = ctx.s % ctx.width;
    let mut cursor = ctx.s;
    let mut node_count = 1;
    let mut path = vec![ctx.s / ctx.width];
    while let Some(p) = ctx.predecessor[cursor] {
        node_count += 1;
        if node_count <= ctx.max_nodes {
            path.push(p / ctx.width);
        }
        cursor = p;
    }
    let nodes = if node_count <= ctx.max_nodes {
        path.reverse();
        Some(path)
    } else {
        None
    };
    witnesses.insert(
        (finding, slot),
        FindingWitness {
            finding,
            slot,
            node: ctx.s / ctx.width,
            pending_slots: (0..ctx.slots)
                .filter(|&i| state(bits, i) == State::Pending)
                .collect(),
            claimed_slots: (0..ctx.slots)
                .filter(|&i| state(bits, i) == State::Claimed)
                .collect(),
            converted_slots: (0..ctx.slots)
                .filter(|&i| converted(bits, ctx.slots, i))
                .collect(),
            node_count,
            nodes,
        },
    );
}

/// All slots represent one occurrence per invocation. Reissue is a finding,
/// not a silent reset: recurring loop events require a richer identity model.
/// The supplied graph is always partial/unattested; no positive proof result.
pub fn analyze(
    inventory: &[Obligation],
    nodes: &[Node],
    boundary: BoundaryKind,
) -> Result<Report, String> {
    analyze_with_witness_budget(inventory, nodes, boundary, 64)
}

/// The witness budget affects display only, never reachability or findings.
pub fn analyze_with_witness_budget(
    inventory: &[Obligation],
    nodes: &[Node],
    boundary: BoundaryKind,
    max_nodes: usize,
) -> Result<Report, String> {
    if !(1..=128).contains(&max_nodes) {
        return Err("obligation witness display budget".into());
    }
    if inventory.len() > MAX_SLOTS || nodes.is_empty() || nodes.len() > MAX_NODES {
        return Err("obligation graph budget".into());
    }
    if inventory.iter().any(|o| !digest(&o.nominal)) {
        return Err("invalid nominal identity".into());
    }
    let mut edge_count = 0usize;
    let mut has_trap = false;
    for node in nodes {
        match node {
            Node::Step { action, targets } => {
                edge_count = edge_count
                    .checked_add(targets.len())
                    .ok_or("edge overflow")?;
                if targets.is_empty()
                    || edge_count > MAX_EDGES
                    || targets.iter().any(|&t| t >= nodes.len())
                    || targets.windows(2).any(|w| w[0] >= w[1])
                {
                    return Err("invalid obligation edges".into());
                }
                match action {
                    Action::Pass => {}
                    Action::Issue(s) | Action::Discharge(s) if *s < inventory.len() => {}
                    Action::Trap(s) if *s < inventory.len() => {
                        has_trap = true;
                    }
                    Action::Claim { slot, nominal, .. }
                        if *slot < inventory.len() && digest(nominal) => {}
                    _ => return Err("invalid obligation action".into()),
                }
            }
            Node::Exit(Exit::Transfer(s)) if *s >= inventory.len() => {
                return Err("invalid transfer slot".into())
            }
            _ => {}
        }
    }
    // Preserve the old product budget when no conversion is present. A trap
    // introduces one sticky provenance bit per slot. Bound allocation/work
    // before exploration, even when the large subgraph is unreachable.
    let width = 1usize << (inventory.len() * if has_trap { 3 } else { 2 });
    if nodes.len() * width > 262144 || edge_count * width > 1048576 {
        return Err("obligation product budget".into());
    }
    let mut seen = vec![false; nodes.len() * width];
    let mut indegree = vec![0usize; seen.len()];
    let mut predecessor = vec![None; seen.len()];
    let mut successors = vec![Vec::new(); seen.len()];
    let mut q = VecDeque::from([0usize]);
    seen[0] = true;
    let mut witnesses = BTreeMap::new();
    while let Some(s) = q.pop_front() {
        let id = s / width;
        let bits = s % width;
        let ctx = RecordContext {
            s,
            width,
            slots: inventory.len(),
            predecessor: &predecessor,
            max_nodes,
        };
        let mut emit = |f, slot| record(&mut witnesses, f, slot, &ctx);
        match &nodes[id] {
            Node::Step { action, targets } => match advance(bits, action, inventory) {
                Err(f) => {
                    let slot = match action {
                        Action::Issue(i) | Action::Discharge(i) | Action::Trap(i) => Some(*i),
                        Action::Claim { slot, .. } => Some(*slot),
                        Action::Pass => None,
                    };
                    emit(f, slot);
                }
                Ok(next_bits) => {
                    for &t in targets {
                        let next = t * width + next_bits;
                        successors[s].push(next);
                        indegree[next] += 1;
                        if !seen[next] {
                            seen[next] = true;
                            predecessor[next] = Some(s);
                            q.push_back(next);
                        }
                    }
                }
            },
            Node::Exit(exit) => {
                let live_slots: Vec<_> = (0..inventory.len())
                    .filter(|&i| live(state(bits, i)))
                    .collect();
                match exit {
                    Exit::Return | Exit::ErrorResponse => {
                        let (empty, nonempty) = if *exit == Exit::Return {
                            (Finding::ReturnWithoutLive, Finding::OutstandingAtReturn)
                        } else {
                            (Finding::ResponseWithoutLive, Finding::OutstandingAtResponse)
                        };
                        if live_slots.is_empty() {
                            emit(empty, None);
                        }
                        for &slot in &live_slots {
                            emit(nonempty, Some(slot));
                        }
                    }
                    Exit::Transfer(slot) => {
                        let selected = live(state(bits, *slot));
                        if !selected {
                            emit(Finding::TransferNotLive, Some(*slot));
                        }
                        if boundary == BoundaryKind::Closed {
                            emit(Finding::ClosedTransfer, Some(*slot));
                        }
                        for &other in &live_slots {
                            if other != *slot {
                                emit(Finding::OtherOutstandingAtTransfer, Some(other));
                            }
                        }
                        if selected && live_slots.len() == 1 && boundary == BoundaryKind::Callable {
                            emit(Finding::CallableTransferCandidate, Some(*slot));
                        }
                    }
                    Exit::Panic => emit(Finding::PanicCleanupUnknown, None),
                    Exit::Cancel => emit(Finding::CancelCleanupUnknown, None),
                    Exit::Gap => emit(Finding::Gap, None),
                }
            }
        }
    }
    let reachable_states = seen.iter().filter(|&&v| v).count();
    for (i, &v) in seen.iter().enumerate() {
        if v && indegree[i] == 0 {
            q.push_back(i);
        }
    }
    let mut removed = 0;
    while let Some(s) = q.pop_front() {
        removed += 1;
        for &next in &successors[s] {
            indegree[next] -= 1;
            if indegree[next] == 0 {
                q.push_back(next);
            }
        }
    }
    let findings = witnesses.keys().map(|(f, _)| *f).collect();
    Ok(Report {
        findings,
        witnesses: witnesses.into_values().collect(),
        reachable_states,
        possible_cycle: removed != reachable_states,
        complete: false,
        proof_available: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn obligation(channel: RecoverableEvent, nominal: char) -> Obligation {
        Obligation {
            channel,
            nominal: nominal.to_string().repeat(64),
        }
    }
    fn step(action: Action, targets: &[usize]) -> Node {
        Node::Step {
            action,
            targets: targets.to_vec(),
        }
    }
    fn claim(slot: usize, o: &Obligation) -> Action {
        Action::Claim {
            slot,
            channel: o.channel,
            nominal: o.nominal.clone(),
        }
    }
    #[test]
    fn claim_is_not_discharge_and_other_origin_is_preserved() {
        let a = obligation(RecoverableEvent::Throw, 'a');
        let b = obligation(RecoverableEvent::Throw, 'a');
        let g = [
            step(Action::Issue(0), &[1]),
            step(Action::Issue(1), &[2]),
            step(claim(0, &a), &[3, 4]),
            Node::Exit(Exit::Return),
            step(Action::Discharge(0), &[5]),
            Node::Exit(Exit::Return),
        ];
        let r = analyze(&[a, b], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings, BTreeSet::from([Finding::OutstandingAtReturn]));
        assert!(!r.complete && !r.proof_available);
    }
    #[test]
    fn mismatches_and_reissue_do_not_create_false_success() {
        let a = obligation(RecoverableEvent::Throw, 'a');
        let b = obligation(RecoverableEvent::Raise, 'a');
        let g = [
            step(Action::Issue(0), &[1, 2]),
            step(claim(0, &b), &[3]),
            step(Action::Issue(0), &[3]),
            Node::Exit(Exit::Return),
        ];
        let r = analyze(&[a], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(
            r.findings,
            BTreeSet::from([Finding::Reissued, Finding::ClaimIdentityMismatch])
        );
    }
    #[test]
    fn explicit_discharge_and_boundary_transfer() {
        let a = obligation(RecoverableEvent::Err, 'b');
        let g = [
            step(Action::Issue(0), &[1, 3]),
            step(claim(0, &a), &[2]),
            step(Action::Discharge(0), &[4]),
            Node::Exit(Exit::Transfer(0)),
            Node::Exit(Exit::Return),
        ];
        let open = analyze(std::slice::from_ref(&a), &g, BoundaryKind::Callable).unwrap();
        assert_eq!(
            open.findings,
            BTreeSet::from([
                Finding::ReturnWithoutLive,
                Finding::CallableTransferCandidate
            ])
        );
        let closed = analyze(&[a], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(
            closed.findings,
            BTreeSet::from([Finding::ReturnWithoutLive, Finding::ClosedTransfer])
        );
    }
    #[test]
    fn unknown_cycles_and_malformed_unreachable_nodes() {
        let g = [step(Action::Pass, &[0, 1]), Node::Exit(Exit::Cancel)];
        let r = analyze(&[], &g, BoundaryKind::Closed).unwrap();
        assert!(r.possible_cycle && r.findings.contains(&Finding::CancelCleanupUnknown));
        assert!(analyze(
            &[],
            &[Node::Exit(Exit::Return), step(Action::Issue(0), &[0])],
            BoundaryKind::Closed
        )
        .is_err());
    }
    #[test]
    fn distinct_live_slots_and_shortest_witnesses_are_preserved() {
        let a = obligation(RecoverableEvent::Throw, 'a');
        let b = a.clone();
        let g = [
            step(Action::Pass, &[1, 2]),
            step(Action::Issue(0), &[3, 4]),
            step(Action::Issue(1), &[3]),
            Node::Exit(Exit::Return),
            step(claim(0, &a), &[3]),
        ];
        let r = analyze(&[a.clone(), b.clone()], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings, BTreeSet::from([Finding::OutstandingAtReturn]));
        assert_eq!(r.witnesses.len(), 2);
        for w in &r.witnesses {
            let slot = w.slot.unwrap();
            assert_eq!(w.nodes, Some(vec![0, slot + 1, 3]));
            assert_eq!(w.pending_slots, vec![slot]);
            assert!(w.claimed_slots.is_empty());
            assert_eq!(w.node_count, 3);
        }
        let short = analyze_with_witness_budget(&[a, b], &g, BoundaryKind::Closed, 2).unwrap();
        assert_eq!(short.findings, r.findings);
        assert_eq!(short.reachable_states, r.reachable_states);
        assert!(short
            .witnesses
            .iter()
            .all(|w| w.nodes.is_none() && w.node_count == 3));
    }
    #[test]
    fn failing_action_and_transfer_keep_exact_responsibility() {
        let a = obligation(RecoverableEvent::Raise, 'a');
        let g = [
            step(Action::Issue(0), &[1]),
            step(Action::Issue(1), &[2]),
            step(claim(0, &a), &[3, 4]),
            Node::Exit(Exit::Transfer(0)),
            step(Action::Discharge(1), &[5]),
            Node::Exit(Exit::Return),
        ];
        let r = analyze(&[a.clone(), a], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(
            r.findings,
            BTreeSet::from([
                Finding::ClosedTransfer,
                Finding::OtherOutstandingAtTransfer,
                Finding::DischargeNotClaimed
            ])
        );
        for w in r.witnesses {
            assert_eq!(w.pending_slots, vec![1]);
            assert_eq!(w.claimed_slots, vec![0]);
            assert_eq!(
                w.slot,
                Some(if w.finding == Finding::ClosedTransfer {
                    0
                } else {
                    1
                })
            );
        }
        assert!(analyze_with_witness_budget(
            &[],
            &[Node::Exit(Exit::Return)],
            BoundaryKind::Closed,
            0
        )
        .is_err());
    }
    #[test]
    fn all_packed_states_preserve_nonselected_slots() {
        let inventory = vec![obligation(RecoverableEvent::Err, 'b'); 4];
        for bits in 0..256 {
            for slot in 0..4 {
                for action in [
                    Action::Issue(slot),
                    claim(slot, &inventory[slot]),
                    Action::Discharge(slot),
                ] {
                    let expected = match (&action, state(bits, slot)) {
                        (Action::Issue(_), State::Fresh) => Some(State::Pending),
                        (Action::Claim { .. }, State::Pending) => Some(State::Claimed),
                        (Action::Discharge(_), State::Claimed) => Some(State::Discharged),
                        _ => None,
                    };
                    let got = advance(bits, &action, &inventory);
                    assert_eq!(got.is_ok(), expected.is_some());
                    if let (Ok(next), Some(s)) = (got, expected) {
                        assert_eq!(state(next, slot), s);
                        for other in 0..4 {
                            if other != slot {
                                assert_eq!(state(next, other), state(bits, other));
                            }
                        }
                    }
                }
            }
        }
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
            Action::Claim {
                slot: 0,
                channel: RecoverableEvent::Err,
                nominal: o.nominal.clone(),
            },
            Action::Claim {
                slot: 0,
                channel: RecoverableEvent::Raise,
                nominal: o.nominal.clone(),
            },
            Action::Discharge(0),
        ] {
            for mask in 1..8usize {
                let targets: Vec<usize> = (0..3).filter(|i| mask & (1 << i) != 0).collect();
                choices.push(step(action.clone(), &targets));
            }
        }
        choices.extend([
            Node::Exit(Exit::Return),
            Node::Exit(Exit::Transfer(0)),
            Node::Exit(Exit::Cancel),
        ]);
        let mut configurations = 0;
        for first in &choices {
            for second in &choices {
                for terminal in [
                    Exit::Return,
                    Exit::ErrorResponse,
                    Exit::Transfer(0),
                    Exit::Panic,
                    Exit::Cancel,
                    Exit::Gap,
                ] {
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
                                let channel_now = if provenance {
                                    RecoverableEvent::Err
                                } else {
                                    RecoverableEvent::Throw
                                };
                                let outstanding = phase == 1 || phase == 2;
                                match item {
                                    Node::Step { action, targets } => {
                                        let transition = match action {
                                            Action::Pass => Ok(label),
                                            Action::Trap(_) if phase != 1 => {
                                                Err(Finding::TrapNotPending)
                                            }
                                            Action::Trap(_)
                                                if channel_now != RecoverableEvent::Throw =>
                                            {
                                                Err(Finding::TrapWrongChannel)
                                            }
                                            Action::Trap(_) => Ok(5),
                                            Action::Issue(_) if phase == 0 => Ok(label + 1),
                                            Action::Issue(_) => Err(Finding::Reissued),
                                            Action::Claim { .. } if phase != 1 => {
                                                Err(Finding::ClaimNotPending)
                                            }
                                            Action::Claim {
                                                channel, nominal, ..
                                            } if *channel != channel_now
                                                || nominal != &o.nominal =>
                                            {
                                                Err(Finding::ClaimIdentityMismatch)
                                            }
                                            Action::Claim { .. } => Ok(label + 1),
                                            Action::Discharge(_) if phase == 2 => Ok(label + 1),
                                            Action::Discharge(_) => {
                                                Err(Finding::DischargeNotClaimed)
                                            }
                                        };
                                        match transition {
                                            Ok(next) => {
                                                for &target in targets {
                                                    edges[id][target * 8 + next] = true;
                                                }
                                            }
                                            Err(f) => events[id].push((f, Some(0))),
                                        }
                                    }
                                    Node::Exit(exit) => match exit {
                                        Exit::Return => events[id].push(if outstanding {
                                            (Finding::OutstandingAtReturn, Some(0))
                                        } else {
                                            (Finding::ReturnWithoutLive, None)
                                        }),
                                        Exit::ErrorResponse => events[id].push(if outstanding {
                                            (Finding::OutstandingAtResponse, Some(0))
                                        } else {
                                            (Finding::ResponseWithoutLive, None)
                                        }),
                                        Exit::Transfer(_) => {
                                            if !outstanding {
                                                events[id]
                                                    .push((Finding::TransferNotLive, Some(0)));
                                            }
                                            if boundary == BoundaryKind::Closed {
                                                events[id].push((Finding::ClosedTransfer, Some(0)));
                                            } else if outstanding {
                                                events[id].push((
                                                    Finding::CallableTransferCandidate,
                                                    Some(0),
                                                ));
                                            }
                                        }
                                        Exit::Panic => {
                                            events[id].push((Finding::PanicCleanupUnknown, None))
                                        }
                                        Exit::Cancel => {
                                            events[id].push((Finding::CancelCleanupUnknown, None))
                                        }
                                        Exit::Gap => events[id].push((Finding::Gap, None)),
                                    },
                                }
                            }
                        }
                        let mut distance = [usize::MAX; 24];
                        distance[0] = 1;
                        for _ in 0..24 {
                            for a in 0..24 {
                                if distance[a] == usize::MAX {
                                    continue;
                                }
                                for b in 0..24 {
                                    if edges[a][b] {
                                        distance[b] = distance[b].min(distance[a] + 1);
                                    }
                                }
                            }
                        }
                        let mut closure = edges;
                        for k in 0..24 {
                            for i in 0..24 {
                                if !closure[i][k] {
                                    continue;
                                }
                                let row = closure[k];
                                for (j, &edge) in row.iter().enumerate() {
                                    if edge {
                                        closure[i][j] = true;
                                    }
                                }
                            }
                        }
                        let mut expected = BTreeMap::<(Finding, Option<usize>), usize>::new();
                        for id in 0..24 {
                            if distance[id] == usize::MAX {
                                continue;
                            }
                            for &key in &events[id] {
                                expected
                                    .entry(key)
                                    .and_modify(|n| *n = (*n).min(distance[id]))
                                    .or_insert(distance[id]);
                            }
                        }
                        let report = analyze_with_witness_budget(
                            std::slice::from_ref(&o),
                            &graph,
                            boundary,
                            128,
                        )
                        .unwrap();
                        assert_eq!(
                            report.reachable_states,
                            distance.iter().filter(|&&d| d != usize::MAX).count()
                        );
                        assert_eq!(
                            report.possible_cycle,
                            (0..24).any(|i| distance[i] != usize::MAX && closure[i][i])
                        );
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
                                let candidates: Vec<_> = (0..8)
                                    .map(|s| node * 8 + s)
                                    .filter(|&next| edges[id][next])
                                    .collect();
                                assert_eq!(candidates.len(), 1);
                                id = candidates[0];
                            }
                            assert!(events[id].contains(&(w.finding, w.slot)));
                            assert_eq!(w.pending_slots, if id % 4 == 1 { vec![0] } else { vec![] });
                            assert_eq!(w.claimed_slots, if id % 4 == 2 { vec![0] } else { vec![] });
                            assert_eq!(
                                w.converted_slots,
                                if id % 8 >= 4 { vec![0] } else { vec![] }
                            );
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
        let a = obligation(RecoverableEvent::Throw, 'a');
        let g = [
            step(Action::Issue(0), &[1]),
            step(Action::Trap(0), &[2, 3, 4, 5]),
            Node::Exit(Exit::Return),
            step(claim(0, &a), &[6]),
            step(
                Action::Claim {
                    slot: 0,
                    channel: RecoverableEvent::Err,
                    nominal: a.nominal.clone(),
                },
                &[7],
            ),
            step(Action::Trap(0), &[6]),
            Node::Exit(Exit::Gap),
            step(Action::Discharge(0), &[8]),
            Node::Exit(Exit::Return),
        ];
        let r = analyze(&[a], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(
            r.findings,
            BTreeSet::from([
                Finding::OutstandingAtReturn,
                Finding::ClaimIdentityMismatch,
                Finding::TrapWrongChannel,
                Finding::ReturnWithoutLive
            ])
        );
        for w in &r.witnesses {
            assert_eq!(w.converted_slots, vec![0]);
            if w.finding != Finding::ReturnWithoutLive {
                assert_eq!(w.pending_slots, vec![0]);
            }
        }
    }

    #[test]
    fn trap_cannot_convert_raise_err_fresh_or_claimed() {
        for channel in [RecoverableEvent::Raise, RecoverableEvent::Err] {
            let a = obligation(channel, 'a');
            let g = [
                step(Action::Issue(0), &[1]),
                step(Action::Trap(0), &[2]),
                Node::Exit(Exit::Return),
            ];
            assert_eq!(
                analyze(&[a], &g, BoundaryKind::Closed).unwrap().findings,
                BTreeSet::from([Finding::TrapWrongChannel])
            );
        }
        let a = obligation(RecoverableEvent::Throw, 'a');
        let g = [
            step(Action::Pass, &[1, 2]),
            step(Action::Trap(0), &[4]),
            step(Action::Issue(0), &[3]),
            step(claim(0, &a), &[1]),
            Node::Exit(Exit::Return),
        ];
        let r = analyze(&[a], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings, BTreeSet::from([Finding::TrapNotPending]));
        assert!(r.witnesses[0].converted_slots.is_empty());
    }

    #[test]
    fn trap_does_not_discharge_another_origin_or_permit_closed_transfer() {
        let a = obligation(RecoverableEvent::Throw, 'a');
        let g = [
            step(Action::Issue(0), &[1]),
            step(Action::Issue(1), &[2]),
            step(Action::Trap(0), &[3]),
            Node::Exit(Exit::Transfer(0)),
        ];
        let r = analyze(&[a.clone(), a], &g, BoundaryKind::Closed).unwrap();
        assert_eq!(
            r.findings,
            BTreeSet::from([Finding::ClosedTransfer, Finding::OtherOutstandingAtTransfer])
        );
        for w in &r.witnesses {
            assert_eq!(w.pending_slots, vec![0, 1]);
            assert_eq!(w.converted_slots, vec![0]);
        }
    }

    #[test]
    fn trap_product_budget_rejects_before_exploration() {
        let a = obligation(RecoverableEvent::Throw, 'a');
        let mut g = vec![Node::Exit(Exit::Return); 65];
        g[64] = step(Action::Trap(0), &[0]);
        assert!(analyze(&vec![a; 4], &g, BoundaryKind::Closed).is_err());
    }
}

/// Partial obligation annotation of an already decoded path graph.
/// The wire never supplies independent edges or terminal kinds. This prevents
/// a producer from silently deleting a parent route or inventing a new one.
/// Nominal digests and claim/discharge annotations are still untrusted facts,
/// not proof that a compiler or runtime performed those operations.
#[derive(Clone, Debug)]
pub struct PathObligations {
    parent_sha256: String,
    wire_sha256: String,
    boundary: BoundaryKind,
    slots: Vec<Obligation>,
    origin_nodes: Vec<usize>,
    nodes: Vec<Node>,
}

fn wire_number(s: &str, max: usize) -> Result<usize, String> {
    if s.is_empty()
        || s.len() > 4
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return Err("noncanonical obligation integer".into());
    }
    let n = s
        .parse::<usize>()
        .map_err(|_| "invalid obligation integer".to_string())?;
    if n > max {
        return Err("obligation integer budget".into());
    }
    Ok(n)
}
fn wire_channel(s: &str) -> Result<RecoverableEvent, String> {
    match s {
        "THROW" => Ok(RecoverableEvent::Throw),
        "RAISE" => Ok(RecoverableEvent::Raise),
        "ERR" => Ok(RecoverableEvent::Err),
        _ => Err("unknown obligation channel".into()),
    }
}

impl PathObligations {
    /// Grammar:
    /// atto-path-obligations-v1 TAB parent_wire_sha256 TAB PARTIAL LF
    /// O TAB slot TAB parent_event_node TAB channel TAB nominal_digest LF
    /// N TAB node TAB PASS|ISSUE|TRAP|CLAIM|DISCHARGE|RETURN|RESPONSE|
    ///     TRANSFER|PANIC|CANCEL|GAP [action-specific operands] LF
    /// Z TAB slot_count TAB node_count LF
    /// Every parent event must have exactly one slot in ascending node order,
    /// and every parent node must have exactly one annotation in node order.
    pub fn decode(
        wire: &[u8],
        parent: &crate::error_flow_reference::PartialPathInventory,
    ) -> Result<Self, String> {
        use crate::error_flow_reference::PathNode;
        if wire.len() > 65536 || !wire.is_ascii() || parent.nodes().len() > MAX_NODES {
            return Err("obligation wire or parent budget".into());
        }
        let text = std::str::from_utf8(wire).map_err(|_| "invalid obligation wire".to_string())?;
        let mut lines = text
            .strip_suffix('\n')
            .ok_or("missing obligation newline")?
            .split('\n');
        let expected = format!(
            "atto-path-obligations-v1\t{}\tPARTIAL",
            parent.wire_sha256()
        );
        if lines.next() != Some(expected.as_str()) {
            return Err("obligation parent mismatch".into());
        }
        let origins: Vec<_> = parent
            .events()
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.map(|c| (i, c)))
            .collect();
        if origins.len() > MAX_SLOTS {
            return Err("obligation slot budget".into());
        }
        let mut slots = Vec::new();
        for (slot, &(origin, channel)) in origins.iter().enumerate() {
            let line = lines.next().ok_or("missing obligation origin")?;
            if line.len() > 256 {
                return Err("obligation line budget".into());
            }
            let fields: Vec<_> = line.split('\t').collect();
            match fields.as_slice() {
                ["O", s, n, c, nominal]
                    if wire_number(s, MAX_SLOTS - 1)? == slot
                        && wire_number(n, MAX_NODES - 1)? == origin
                        && wire_channel(c)? == channel
                        && digest(nominal) =>
                {
                    slots.push(Obligation {
                        channel,
                        nominal: (*nominal).to_owned(),
                    });
                }
                _ => return Err("obligation origin mismatch".into()),
            }
        }
        let mut nodes = Vec::new();
        for (id, node) in parent.nodes().iter().enumerate() {
            let line = lines.next().ok_or("missing obligation annotation")?;
            if line.len() > 256 {
                return Err("obligation line budget".into());
            }
            let fields: Vec<_> = line.split('\t').collect();
            let ["N", n, kind, rest @ ..] = fields.as_slice() else {
                return Err("invalid obligation annotation".into());
            };
            if wire_number(n, MAX_NODES - 1)? != id {
                return Err("unordered obligation annotation".into());
            }
            let slot = |s: &str| -> Result<usize, String> {
                let v = wire_number(s, MAX_SLOTS - 1)?;
                if v >= slots.len() {
                    return Err("unknown obligation slot".into());
                }
                Ok(v)
            };
            let item = match node {
                PathNode::Step { targets, .. } => {
                    let action = if parent.events()[id].is_some() {
                        match (*kind, rest) {
                            ("ISSUE", [s]) => {
                                let v = slot(s)?;
                                if origins[v].0 != id {
                                    return Err("issue origin mismatch".into());
                                }
                                Action::Issue(v)
                            }
                            _ => return Err("parent error event requires issue".into()),
                        }
                    } else {
                        match (*kind, rest) {
                            ("PASS", []) => Action::Pass,
                            ("TRAP", [s]) => Action::Trap(slot(s)?),
                            ("CLAIM", [s, c, d]) if digest(d) => Action::Claim {
                                slot: slot(s)?,
                                channel: wire_channel(c)?,
                                nominal: (*d).to_owned(),
                            },
                            ("DISCHARGE", [s]) => Action::Discharge(slot(s)?),
                            _ => return Err("invalid non-event annotation".into()),
                        }
                    };
                    Node::Step {
                        action,
                        targets: targets.clone(),
                    }
                }
                terminal => {
                    let exit = match (terminal, *kind, rest) {
                        (PathNode::Return, "RETURN", []) => Exit::Return,
                        (PathNode::ErrorResponse, "RESPONSE", []) => Exit::ErrorResponse,
                        (PathNode::Propagate, "TRANSFER", [s]) => Exit::Transfer(slot(s)?),
                        (PathNode::Panic, "PANIC", []) => Exit::Panic,
                        (PathNode::Cancelled, "CANCEL", []) => Exit::Cancel,
                        (PathNode::Pending | PathNode::Gap, "GAP", []) => Exit::Gap,
                        _ => return Err("obligation terminal mismatch".into()),
                    };
                    Node::Exit(exit)
                }
            };
            nodes.push(item);
        }
        let footer = lines.next().ok_or("missing obligation footer")?;
        let fields: Vec<_> = footer.split('\t').collect();
        match fields.as_slice() {
            ["Z", s, n]
                if wire_number(s, MAX_SLOTS)? == slots.len()
                    && wire_number(n, MAX_NODES)? == nodes.len()
                    && lines.next().is_none() => {}
            _ => return Err("invalid obligation footer".into()),
        }
        // Validate the full product budget and graph, including unreachable annotations.
        analyze(&slots, &nodes, parent.boundary())?;
        Ok(Self {
            parent_sha256: parent.wire_sha256().to_owned(),
            wire_sha256: crate::update::hex_sha256(wire),
            boundary: parent.boundary(),
            slots,
            origin_nodes: origins.iter().map(|x| x.0).collect(),
            nodes,
        })
    }
    pub fn parent_sha256(&self) -> &str {
        &self.parent_sha256
    }
    pub fn wire_sha256(&self) -> &str {
        &self.wire_sha256
    }
    pub fn origin_nodes(&self) -> &[usize] {
        &self.origin_nodes
    }
    pub fn obligations(&self) -> &[Obligation] {
        &self.slots
    }
    pub fn report(&self, max_nodes: usize) -> Result<Report, String> {
        analyze_with_witness_budget(&self.slots, &self.nodes, self.boundary, max_nodes)
    }
}

#[cfg(test)]
mod path_obligation_wire_tests {
    use super::*;
    use crate::error_call_sidecar::CallInventory;
    use crate::error_flow_reference::PartialPathInventory;
    use crate::error_site_sidecar::Profile;
    fn parent() -> PartialPathInventory {
        let g = CallInventory::decode(
            include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv"),
            include_bytes!("../tests/fixtures/error-calls-v1.tsv"),
            b"fixture\n",
            "src/calls.atto",
            Profile::Compatibility,
        )
        .unwrap();
        let root = g.lexical().sites()[0].key.clone();
        let wire=format!("atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tTHROW\t1\nN\t1\tSTEP\t2\t4\nN\t2\tSTEP\t3\nN\t3\tSTEP\t4\nN\t4\tRETURN\nZ\t5\t5\n",g.graph_sha256());
        PartialPathInventory::decode(wire.as_bytes(), &g, &root, BoundaryKind::Closed).unwrap()
    }
    fn wire(p: &PartialPathInventory) -> String {
        let d = "a".repeat(64);
        format!("atto-path-obligations-v1\t{}\tPARTIAL\nO\t0\t0\tTHROW\t{d}\nN\t0\tISSUE\t0\nN\t1\tTRAP\t0\nN\t2\tCLAIM\t0\tERR\t{d}\nN\t3\tDISCHARGE\t0\nN\t4\tRETURN\nZ\t1\t5\n",p.wire_sha256())
    }
    #[test]
    fn annotations_inherit_all_parent_edges_and_retain_leaking_branch() {
        let p = parent();
        let w = wire(&p);
        let a = PathObligations::decode(w.as_bytes(), &p).unwrap();
        assert_eq!(a.parent_sha256(), p.wire_sha256());
        assert_eq!(a.origin_nodes(), &[0]);
        let r = a.report(128).unwrap();
        assert_eq!(
            r.findings,
            BTreeSet::from([Finding::OutstandingAtReturn, Finding::ReturnWithoutLive])
        );
        let leak = r
            .witnesses
            .iter()
            .find(|w| w.finding == Finding::OutstandingAtReturn)
            .unwrap();
        assert_eq!(leak.nodes, Some(vec![0, 1, 4]));
        assert_eq!(leak.converted_slots, vec![0]);
        assert!(!r.complete && !r.proof_available);
    }
    #[test]
    fn rejects_stale_duplicate_missing_and_rewritten_parent_facts() {
        let p = parent();
        let w = wire(&p);
        for bad in [
            w.replace(p.wire_sha256(), &"0".repeat(64)),
            w.replace("PARTIAL", "COMPLETE"),
            w.replace("O\t0\t0\tTHROW", "O\t0\t1\tTHROW"),
            w.replace("O\t0\t0\tTHROW", "O\t0\t0\tRAISE"),
            w.replace("N\t0\tISSUE\t0", "N\t0\tPASS"),
            w.replace("N\t1\tTRAP\t0", "N\t1\tISSUE\t0"),
            w.replace("N\t1\tTRAP\t0", "N\t1\tTRAP\t1"),
            w.replace("N\t1\tTRAP\t0", "N\t01\tTRAP\t0"),
            w.replace("N\t1\tTRAP\t0", "N\t1\tTRAP\t0\t4"),
            w.replace("N\t4\tRETURN", "N\t4\tGAP"),
            w.replace("N\t3\tDISCHARGE\t0\n", ""),
            w.replace("Z\t1\t5", "Z\t0\t5"),
            w.trim_end().to_owned(),
            format!("{w}Z\t1\t5\n"),
        ] {
            assert!(
                PathObligations::decode(bad.as_bytes(), &p).is_err(),
                "{bad}"
            );
        }
    }
    #[test]
    fn same_nominal_origins_remain_distinct_and_cannot_swap_slots() {
        let g = CallInventory::decode(
            include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv"),
            include_bytes!("../tests/fixtures/error-calls-v1.tsv"),
            b"fixture\n",
            "src/calls.atto",
            Profile::Compatibility,
        )
        .unwrap();
        let root = g.lexical().sites()[0].key.clone();
        let w=format!("atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tTHROW\t1\nN\t1\tTHROW\t2\nN\t2\tSTEP\t3\nN\t3\tSTEP\t4\nN\t4\tRETURN\nZ\t5\t4\n",g.graph_sha256());
        let p =
            PartialPathInventory::decode(w.as_bytes(), &g, &root, BoundaryKind::Closed).unwrap();
        let d = "a".repeat(64);
        let a=format!("atto-path-obligations-v1\t{}\tPARTIAL\nO\t0\t0\tTHROW\t{d}\nO\t1\t1\tTHROW\t{d}\nN\t0\tISSUE\t0\nN\t1\tISSUE\t1\nN\t2\tCLAIM\t0\tTHROW\t{d}\nN\t3\tDISCHARGE\t0\nN\t4\tRETURN\nZ\t2\t5\n",p.wire_sha256());
        let decoded = PathObligations::decode(a.as_bytes(), &p).unwrap();
        assert_eq!(decoded.origin_nodes(), &[0, 1]);
        let r = decoded.report(128).unwrap();
        assert_eq!(r.findings, BTreeSet::from([Finding::OutstandingAtReturn]));
        assert_eq!(r.witnesses[0].slot, Some(1));
        assert_eq!(r.witnesses[0].pending_slots, vec![1]);
        for bad in [
            a.replace("N\t1\tISSUE\t1", "N\t1\tISSUE\t0"),
            a.replace("O\t1\t1\tTHROW", "O\t1\t0\tTHROW"),
        ] {
            assert!(PathObligations::decode(bad.as_bytes(), &p).is_err());
        }
    }

    #[test]
    fn every_parent_edge_survives_annotation_and_digest_binds_topology() {
        use crate::error_flow_reference::PathNode;
        let g = CallInventory::decode(
            include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv"),
            include_bytes!("../tests/fixtures/error-calls-v1.tsv"),
            b"fixture\n",
            "src/calls.atto",
            Profile::Compatibility,
        )
        .unwrap();
        let root = g.lexical().sites()[0].key.clone();
        let d = "a".repeat(64);
        let mut configurations = 0;
        // A fixed event origin and three acyclic nodes; every nonempty
        // ascending successor subset is enumerated, including bypass edges.
        for mask0 in 1..8usize {
            for mask1 in 1..4usize {
                let t0: Vec<usize> = (1..4).filter(|i| mask0 & (1 << (i - 1)) != 0).collect();
                let t1: Vec<usize> = (2..4).filter(|i| mask1 & (1 << (i - 2)) != 0).collect();
                let tabs = |ts: &[usize]| {
                    ts.iter()
                        .map(|v| format!("\t{v}"))
                        .collect::<Vec<_>>()
                        .join("")
                };
                let edges = t0.len() + t1.len() + 1;
                let parent_wire=format!("atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tTHROW{}\nN\t1\tSTEP{}\nN\t2\tSTEP\t3\nN\t3\tRETURN\nZ\t4\t{edges}\n",
                    g.graph_sha256(),tabs(&t0),tabs(&t1));
                let p = PartialPathInventory::decode(
                    parent_wire.as_bytes(),
                    &g,
                    &root,
                    BoundaryKind::Closed,
                )
                .unwrap();
                let wire=format!("atto-path-obligations-v1\t{}\tPARTIAL\nO\t0\t0\tTHROW\t{d}\nN\t0\tISSUE\t0\nN\t1\tCLAIM\t0\tTHROW\t{d}\nN\t2\tDISCHARGE\t0\nN\t3\tRETURN\nZ\t1\t4\n",p.wire_sha256());
                let a = PathObligations::decode(wire.as_bytes(), &p).unwrap();
                assert_eq!(a.nodes.len(), p.nodes().len());
                for (source, annotated) in p.nodes().iter().zip(&a.nodes) {
                    match (source, annotated) {
                        (
                            PathNode::Step { targets: left, .. },
                            Node::Step { targets: right, .. },
                        ) => assert_eq!(left, right),
                        (PathNode::Return, Node::Exit(Exit::Return)) => {}
                        _ => panic!("parent topology changed"),
                    }
                }
                // A direct bypass reaches the terminal with live responsibility,
                // even if another route claims and discharges that obligation.
                let r = a.report(128).unwrap();
                assert_eq!(
                    r.findings.contains(&Finding::OutstandingAtReturn),
                    t0.contains(&3) || (t0.contains(&1) && t1.contains(&3))
                );
                assert_eq!(
                    r.findings.contains(&Finding::ReturnWithoutLive),
                    t0.contains(&1) && t1.contains(&2)
                );
                let changed = parent_wire.replace(
                    &format!("N\t0\tTHROW{}", tabs(&t0)),
                    &format!("N\t0\tTHROW{}", if mask0 == 1 { "\t2" } else { "\t1" }),
                );
                // Correct the footer for the replacement graph before decoding.
                let changed = changed.replace(
                    &format!("Z\t4\t{edges}\n"),
                    &format!("Z\t4\t{}\n", t1.len() + 2),
                );
                let other = PartialPathInventory::decode(
                    changed.as_bytes(),
                    &g,
                    &root,
                    BoundaryKind::Closed,
                )
                .unwrap();
                assert_ne!(p.wire_sha256(), other.wire_sha256());
                assert!(PathObligations::decode(wire.as_bytes(), &other).is_err());
                assert!(!r.complete && !r.proof_available);
                configurations += 1;
            }
        }
        assert_eq!(configurations, 21);
    }
}
