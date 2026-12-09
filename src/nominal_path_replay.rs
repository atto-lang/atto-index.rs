//! Restricted structural graph-path replay against the nominal claim ledger.
//! No compiler provenance, source authentication, actual recovery or proof authority.
use crate::error_flow_reference::{BoundaryKind, RecoverableEvent};
use crate::error_obligation_reference::{analyze, Action, Exit, Node, Obligation};
use crate::nominal_claim_ledger::{Channel, Disposition, Ledger, Origin, State};
use crate::nominal_snapshot_reference::{Key, Snapshot};
use crate::update::hex_sha256;

fn channel(value: RecoverableEvent) -> Channel {
    match value {
        RecoverableEvent::Throw => Channel::Throw,
        RecoverableEvent::Raise => Channel::Raise,
        RecoverableEvent::Err => Channel::Err,
    }
}

/// Candidate graph identity for a snapshot-local key, not a declaration signature.
pub fn nominal_digest(key: &Key) -> String {
    hex_sha256(format!("atto-nominal-path-key-v1\n{}\n{}\n", key.snapshot, key.ordinal).as_bytes())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Replay {
    pub states: Vec<State>,
    pub converted_slots: Vec<usize>,
    pub outstanding: usize,
    pub exit: Exit,
}

/// Exact-nominal graph claims only. Every discharge needs a separate modeled
/// disposition. Graph node IDs are structural sites, not compiler-selected IDs.
/// A successful replay is a candidate trace, never a verified boundary outcome.
pub fn replay(
    snapshot: &Snapshot, inventory: &[Obligation], origins: &[Origin],
    nodes: &[Node], boundary: BoundaryKind, path: &[usize],
    dispositions: &[Option<Disposition>],
) -> Result<Replay, String> {
    if path.is_empty() || path.len() > 128 || path[0] != 0
        || dispositions.len() != path.len() || origins.len() != inventory.len()
        || origins.len() > 4 {
        return Err("invalid replay inventory or path budget".into());
    }
    // Reuse the graph's complete structural input validation and work bounds.
    let _ = analyze(inventory, nodes, boundary)?;
    for (obligation, origin) in inventory.iter().zip(origins) {
        if channel(obligation.channel) != origin.channel
            || obligation.nominal != nominal_digest(&origin.payload)
            || snapshot.key(origin.payload.ordinal).as_ref() != Some(&origin.payload) {
            return Err("nominal inventory mismatch".into());
        }
    }
    // Ephemeral path binding, internal to this replay. Not a wire digest.
    let binding = hex_sha256(format!("{}:{:?}:{:?}:{:?}", snapshot.digest(), inventory, nodes, path).as_bytes());
    let mut ledger = Ledger::new(snapshot, &binding, origins.to_vec())?;
    let mut claim_sites = [None; 4];
    for (i, &id) in path.iter().enumerate() {
        let node = nodes.get(id).ok_or("invalid replay node")?;
        match node {
            Node::Step { action, targets } => {
                let next = path.get(i + 1).ok_or("missing terminal node")?;
                if !targets.contains(next) { return Err("invalid replay edge".into()); }
                if !matches!(action, Action::Discharge(_)) && dispositions[i].is_some() {
                    return Err("unexpected disposition".into());
                }
                let admitted = match action {
                    Action::Pass => true,
                    Action::Issue(slot) => ledger.issue(&binding, *slot),
                    Action::Trap(slot) => ledger.trap(&binding, *slot),
                    Action::Claim { slot, channel: effective, nominal } => {
                        let origin = &origins[*slot];
                        if *nominal != nominal_digest(&origin.payload) {
                            return Err("graph claim identity mismatch".into());
                        }
                        let accepted = ledger.claim(&binding, *slot, channel(*effective), &origin.payload, id);
                        if accepted { claim_sites[*slot] = Some(id); }
                        accepted
                    }
                    Action::Discharge(slot) => {
                        let site = claim_sites[*slot].ok_or("missing claim site")?;
                        let disposition = dispositions[i].ok_or("missing explicit disposition")?;
                        ledger.discharge(&binding, *slot, &origins[*slot].payload, site, disposition)
                    }
                };
                if !admitted { return Err("ledger rejected graph transition".into()); }
            }
            Node::Exit(exit) => {
                if i + 1 != path.len() || dispositions[i].is_some() {
                    return Err("invalid terminal replay".into());
                }
                return Ok(Replay {
                    states: (0..origins.len()).map(|slot| ledger.state(slot).unwrap()).collect(),
                    converted_slots: (0..origins.len()).filter(|&slot| ledger.converted(slot) == Some(true)).collect(),
                    outstanding: ledger.outstanding(),
                    exit: exit.clone(),
                });
            }
        }
    }
    Err("missing terminal replay".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nominal_snapshot_reference::{validate, Payload, Type};

    #[test]
    fn replay_preserves_trap_and_requires_disposition() {
        let scope = "a".repeat(64);
        let types = [Type { id: 0, parents: vec![] }];
        let s = validate(&scope, &types, true).unwrap();
        let key = s.key(0).unwrap();
        let nominal = nominal_digest(&key);
        let origin = Origin { channel: Channel::Throw, payload: key, mode: Payload::Exact };
        let inventory = vec![Obligation { channel: RecoverableEvent::Throw, nominal: nominal.clone() }; 2];
        let origins = vec![origin; 2];
        let step = |action, target| Node::Step { action, targets: vec![target] };
        let nodes = vec![
            step(Action::Issue(0), 1),
            step(Action::Issue(1), 2),
            step(Action::Trap(0), 3),
            step(Action::Claim { slot: 0, channel: RecoverableEvent::Err, nominal }, 4),
            step(Action::Discharge(0), 5),
            Node::Exit(Exit::Return),
        ];
        let path = [0,1,2,3,4,5];
        let mut dispositions = [None; 6];
        assert!(replay(&s, &inventory, &origins, &nodes, BoundaryKind::Closed, &path, &dispositions).is_err());
        dispositions[4] = Some(Disposition::Recovered);
        let result = replay(&s, &inventory, &origins, &nodes, BoundaryKind::Closed, &path, &dispositions).unwrap();
        assert_eq!(result.states, vec![State::Discharged, State::Pending]);
        assert_eq!(result.converted_slots, vec![0]);
        assert_eq!(result.outstanding, 1);
        assert_eq!(result.exit, Exit::Return);
        let report = analyze(&inventory, &nodes, BoundaryKind::Closed).unwrap();
        assert!(report.findings.contains(&crate::error_obligation_reference::Finding::OutstandingAtReturn));
        assert!(!report.proof_available);
        assert!(replay(&s, &inventory, &origins, &nodes, BoundaryKind::Closed, &[0,2,3,4,5], &[None;5]).is_err());
        let mut wrong = nodes.clone();
        if let Node::Step { action: Action::Claim { channel, .. }, .. } = &mut wrong[3] {
            *channel = RecoverableEvent::Throw;
        }
        assert!(replay(&s, &inventory, &origins, &wrong, BoundaryKind::Closed, &path, &dispositions).is_err());
        let foreign = validate(&"b".repeat(64), &types, true).unwrap();
        assert!(replay(&foreign, &inventory, &origins, &nodes, BoundaryKind::Closed, &path, &dispositions).is_err());
        dispositions[2] = Some(Disposition::Dismissed);
        assert!(replay(&s, &inventory, &origins, &nodes, BoundaryKind::Closed, &path, &dispositions).is_err());
    }
}
