//! Partial obligation annotations on an already admitted path inventory.
//! No replacement CFG, nominal type attestation or proof of discharge.
use crate::error_flow_reference::{BoundaryKind, PartialPathInventory, PathNode, RecoverableEvent};
use crate::error_obligation_reference::{
    self as reference, Action, Exit, Node, Obligation, Report,
};

const MAX_WIRE: usize = 64 * 1024;
const MAX_NODES: usize = 256;
const MAX_SLOTS: usize = 4;

#[derive(Debug)]
pub struct Inventory {
    path_sha256: String,
    wire_sha256: String,
    boundary: BoundaryKind,
    slots: Vec<Obligation>,
    event_nodes: Vec<usize>,
    nodes: Vec<Node>,
}

fn number(s: &str, max: usize) -> Result<usize, String> {
    if s.is_empty()
        || s.len() > 3
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return Err("noncanonical obligation integer".into());
    }
    let n = s
        .parse::<usize>()
        .map_err(|_| "invalid obligation integer".to_owned())?;
    if n > max {
        return Err("obligation integer budget".into());
    }
    Ok(n)
}
fn digest(s: &str) -> Result<String, String> {
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid nominal digest".into());
    }
    Ok(s.to_owned())
}
fn channel(s: &str) -> Result<RecoverableEvent, String> {
    match s {
        "THROW" => Ok(RecoverableEvent::Throw),
        "RAISE" => Ok(RecoverableEvent::Raise),
        "ERR" => Ok(RecoverableEvent::Err),
        _ => Err("invalid claim channel".into()),
    }
}

impl Inventory {
    /// The parent has already bound the lexical/source snapshot and boundary.
    /// Every recoverable event is mapped to exactly one one-shot slot.
    /// No edge or terminal can be introduced, deleted or replaced by this wire.
    pub fn decode(wire: &[u8], parent: &PartialPathInventory) -> Result<Self, String> {
        if wire.len() > MAX_WIRE || !wire.is_ascii() || parent.nodes().len() > MAX_NODES {
            return Err("obligation annotation budget or encoding".into());
        }
        let text = std::str::from_utf8(wire).map_err(|_| "invalid obligation wire".to_owned())?;
        let mut lines = text
            .strip_suffix('\n')
            .ok_or("missing obligation newline")?
            .split('\n');
        let header = format!(
            "atto-error-obligations-v1\t{}\tPARTIAL",
            parent.wire_sha256()
        );
        if lines.next() != Some(header.as_str()) {
            return Err("obligation parent mismatch".into());
        }
        let mut slots = Vec::new();
        let mut event_nodes = Vec::new();
        let mut annotations = vec![None; parent.nodes().len()];
        let mut transfers = vec![None; parent.nodes().len()];
        let mut prior = None;
        let mut actions = 0;
        loop {
            let line = lines.next().ok_or("missing obligation footer")?;
            if line.len() > 256 {
                return Err("obligation row budget".into());
            }
            let fields: Vec<_> = line.split('\t').collect();
            match fields.as_slice() {
                ["S", slot, event, nominal] => {
                    if prior.is_some()
                        || slots.len() == MAX_SLOTS
                        || number(slot, MAX_SLOTS - 1)? != slots.len()
                    {
                        return Err("unordered or excessive obligation slots".into());
                    }
                    let id = number(event, MAX_NODES - 1)?;
                    if event_nodes.last().is_some_and(|&p| p >= id) {
                        return Err("duplicate or unordered event".into());
                    }
                    let ch = parent
                        .events()
                        .get(id)
                        .copied()
                        .flatten()
                        .ok_or("unknown recoverable event")?;
                    annotations[id] = Some(Action::Issue(slots.len()));
                    slots.push(Obligation {
                        channel: ch,
                        nominal: digest(nominal)?,
                    });
                    event_nodes.push(id);
                }
                ["A", node, kind, slot, rest @ ..] => {
                    let id = number(node, MAX_NODES - 1)?;
                    let slot = number(slot, MAX_SLOTS - 1)?;
                    if slot >= slots.len() || prior.is_some_and(|p| p >= id) {
                        return Err("unknown slot or unordered annotation".into());
                    }
                    prior = Some(id);
                    actions += 1;
                    match (parent.nodes().get(id), *kind, rest) {
                        (
                            Some(PathNode::Step {
                                recoverable_event: false,
                                ..
                            }),
                            "CLAIM",
                            [ch, nominal],
                        ) => {
                            annotations[id] = Some(Action::Claim {
                                slot,
                                channel: channel(ch)?,
                                nominal: digest(nominal)?,
                            });
                        }
                        (
                            Some(PathNode::Step {
                                recoverable_event: false,
                                ..
                            }),
                            "DISCHARGE",
                            [],
                        ) => {
                            annotations[id] = Some(Action::Discharge(slot));
                        }
                        (Some(PathNode::Propagate), "TRANSFER", []) => transfers[id] = Some(slot),
                        _ => return Err("annotation disagrees with parent node kind".into()),
                    }
                }
                ["Z", s, a] => {
                    if number(s, MAX_SLOTS)? != slots.len()
                        || number(a, MAX_NODES)? != actions
                        || lines.next().is_some()
                    {
                        return Err("incorrect obligation footer".into());
                    }
                    break;
                }
                _ => return Err("unknown obligation annotation".into()),
            }
        }
        if parent
            .events()
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.map(|_| i))
            .ne(event_nodes.iter().copied())
        {
            return Err("incomplete recoverable event mapping".into());
        }
        let mut nodes = Vec::with_capacity(parent.nodes().len());
        for (id, node) in parent.nodes().iter().enumerate() {
            nodes.push(match node {
                PathNode::Step { targets, .. } => Node::Step {
                    action: annotations[id].take().unwrap_or(Action::Pass),
                    targets: targets.clone(),
                },
                PathNode::Return => Node::Exit(Exit::Return),
                PathNode::ErrorResponse => Node::Exit(Exit::ErrorResponse),
                PathNode::Propagate => Node::Exit(Exit::Transfer(
                    transfers[id].ok_or("missing transfer annotation")?,
                )),
                PathNode::Panic => Node::Exit(Exit::Panic),
                PathNode::Cancelled => Node::Exit(Exit::Cancel),
                PathNode::Pending | PathNode::Gap => Node::Exit(Exit::Gap),
            });
        }
        // Enforce the reference's graph/edge budgets and validate every node.
        // Findings are allowed; malformed input is not.
        reference::analyze_with_witness_budget(&slots, &nodes, parent.boundary(), 1)?;
        Ok(Self {
            path_sha256: parent.wire_sha256().to_owned(),
            wire_sha256: crate::update::hex_sha256(wire),
            boundary: parent.boundary(),
            slots,
            event_nodes,
            nodes,
        })
    }
    pub fn path_sha256(&self) -> &str {
        &self.path_sha256
    }
    pub fn wire_sha256(&self) -> &str {
        &self.wire_sha256
    }
    pub fn event_nodes(&self) -> &[usize] {
        &self.event_nodes
    }
    pub fn obligations(&self) -> &[Obligation] {
        &self.slots
    }
    pub fn analyze(&self, max_nodes: usize) -> Result<Report, String> {
        reference::analyze_with_witness_budget(&self.slots, &self.nodes, self.boundary, max_nodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        error_call_sidecar::CallInventory, error_obligation_reference::Finding,
        error_site_sidecar::Profile,
    };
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
        let wire=format!("atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tSTEP\t1\t2\nN\t1\tTHROW\t3\nN\t2\tTHROW\t5\nN\t3\tSTEP\t4\nN\t4\tSTEP\t6\nN\t5\tPROPAGATE\nN\t6\tRETURN\nZ\t7\t6\n",g.graph_sha256());
        PartialPathInventory::decode(wire.as_bytes(), &g, &root, BoundaryKind::Closed).unwrap()
    }
    fn wire(p: &PartialPathInventory) -> String {
        let a = "a".repeat(64);
        format!("atto-error-obligations-v1\t{}\tPARTIAL\nS\t0\t1\t{a}\nS\t1\t2\t{a}\nA\t3\tCLAIM\t0\tTHROW\t{a}\nA\t4\tDISCHARGE\t0\nA\t5\tTRANSFER\t1\nZ\t2\t3\n",p.wire_sha256())
    }
    #[test]
    fn binds_distinct_same_type_origins_to_admitted_path_topology() {
        let p = parent();
        let w = wire(&p);
        let i = Inventory::decode(w.as_bytes(), &p).unwrap();
        assert_eq!(i.path_sha256(), p.wire_sha256());
        assert_eq!(i.event_nodes(), &[1, 2]);
        assert_eq!(i.wire_sha256(), crate::update::hex_sha256(w.as_bytes()));
        let r = i.analyze(128).unwrap();
        assert_eq!(
            r.findings,
            std::collections::BTreeSet::from([Finding::ReturnWithoutLive, Finding::ClosedTransfer])
        );
        let e = r
            .witnesses
            .iter()
            .find(|w| w.finding == Finding::ClosedTransfer)
            .unwrap();
        assert_eq!(e.slot, Some(1));
        assert_eq!(e.nodes, Some(vec![0, 2, 5]));
        assert!(!r.complete && !r.proof_available);
    }
    #[test]
    fn rejects_stale_incomplete_or_topology_changing_annotations() {
        let p = parent();
        let w = wire(&p);
        for bad in [
            w.replace(p.wire_sha256(), &"0".repeat(64)),
            w.replace("PARTIAL", "COMPLETE"),
            w.replace("S\t1\t2", "S\t1\t1"),
            w.replace("S\t1\t2", "S\t1\t6"),
            w.replace("A\t3\tCLAIM", "A\t1\tCLAIM"),
            w.replace("A\t4\tDISCHARGE", "A\t6\tDISCHARGE"),
            w.replace("A\t5\tTRANSFER\t1\n", "")
                .replace("Z\t2\t3", "Z\t2\t2"),
            w.replace("A\t3\tCLAIM", "A\t03\tCLAIM"),
            w.replace("Z\t2\t3", "Z\t2\t4"),
            w.trim_end().to_owned(),
        ] {
            assert!(Inventory::decode(bad.as_bytes(), &p).is_err(), "{bad}");
        }
        let wrong = w.replace("CLAIM\t0\tTHROW", "CLAIM\t0\tRAISE");
        let i = Inventory::decode(wrong.as_bytes(), &p).unwrap();
        assert!(i
            .analyze(64)
            .unwrap()
            .findings
            .contains(&Finding::ClaimIdentityMismatch));
    }
}
