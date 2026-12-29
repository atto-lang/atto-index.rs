//! Bounded structural reference for error disposition, NOT a proof checker.
//! Input completeness is a caller assertion; it is not independently certified.
//! No source parsing, live compiler facts, database or MCP admission here.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Local,
    DeclaredEscape,
    Supervised,
    RootFailure,
    PendingResult,
    Forbidden,
}

#[derive(Clone, Debug)]
pub enum Node {
    Routes(Vec<usize>),
    Terminal(Disposition),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    StructurallyCoveredLocal,
    StructurallyCoveredNonlocal,
    ForbiddenRoute,
    Unknown,
}

/// Classify all structurally reachable branches, not path feasibility.
/// A cycle, pending Result, gap, budget violation or incomplete inventory
/// prevents a positive classification. An empty origin list is never proof
/// of absence. Only independently checked certificates may establish proof.
pub fn classify(nodes: &[Node], origins: &[usize], inventory_complete: bool) -> Coverage {
    const MAX_NODES: usize = 4096;
    const MAX_EDGES: usize = 32768;
    if !inventory_complete
        || nodes.is_empty()
        || nodes.len() > MAX_NODES
        || origins.is_empty()
        || origins.len() > MAX_NODES
    {
        return Coverage::Unknown;
    }

    let mut edges = 0usize;
    for node in nodes {
        if let Node::Routes(targets) = node {
            let Some(total) = edges.checked_add(targets.len()) else {
                return Coverage::Unknown;
            };
            edges = total;
            if edges > MAX_EDGES
                || targets.is_empty()
                || targets.iter().any(|&target| target >= nodes.len())
            {
                return Coverage::Unknown;
            }
        }
    }
    if origins.iter().any(|&origin| origin >= nodes.len()) {
        return Coverage::Unknown;
    }

    let mut reachable = vec![false; nodes.len()];
    let mut queue = VecDeque::new();
    for &origin in origins {
        if !reachable[origin] {
            reachable[origin] = true;
            queue.push_back(origin);
        }
    }
    let mut indegree = vec![0usize; nodes.len()];
    let mut nonlocal = false;
    let mut unknown = false;
    let mut forbidden = false;
    while let Some(id) = queue.pop_front() {
        match &nodes[id] {
            Node::Routes(targets) => {
                for &target in targets {
                    indegree[target] += 1;
                    if !reachable[target] {
                        reachable[target] = true;
                        queue.push_back(target);
                    }
                }
            }
            Node::Terminal(Disposition::Local) => {}
            Node::Terminal(Disposition::Forbidden) => forbidden = true,
            Node::Terminal(Disposition::PendingResult) | Node::Unknown => unknown = true,
            Node::Terminal(_) => nonlocal = true,
        }
    }

    // Kahn elimination on the reachable subgraph: a reachable cycle
    // may diverge even when there is also an exit. No liveness inference.
    let count = reachable.iter().filter(|&&seen| seen).count();
    for (id, &seen) in reachable.iter().enumerate() {
        if seen && indegree[id] == 0 {
            queue.push_back(id);
        }
    }
    let mut removed = 0;
    while let Some(id) = queue.pop_front() {
        removed += 1;
        if let Node::Routes(targets) = &nodes[id] {
            for &target in targets {
                indegree[target] -= 1;
                if indegree[target] == 0 {
                    queue.push_back(target);
                }
            }
        }
    }
    // Unknown takes precedence: a structural forbidden route is not a
    // verified feasible counterexample, especially in an incomplete graph.
    if unknown || removed != count {
        Coverage::Unknown
    } else if forbidden {
        Coverage::ForbiddenRoute
    } else if nonlocal {
        Coverage::StructurallyCoveredNonlocal
    } else {
        Coverage::StructurallyCoveredLocal
    }
}

#[cfg(test)]
mod tests {
    use super::{classify, Coverage, Disposition, Node};

    #[test]
    fn all_terminal_pairs_are_classified_conservatively() {
        let dispositions = [
            Disposition::Local,
            Disposition::DeclaredEscape,
            Disposition::Supervised,
            Disposition::RootFailure,
            Disposition::PendingResult,
            Disposition::Forbidden,
        ];
        for a in dispositions {
            for b in dispositions {
                let graph = [
                    Node::Routes(vec![1, 2]),
                    Node::Terminal(a),
                    Node::Terminal(b),
                ];
                let expected = if [a, b].contains(&Disposition::PendingResult) {
                    Coverage::Unknown
                } else if [a, b].contains(&Disposition::Forbidden) {
                    Coverage::ForbiddenRoute
                } else if a == Disposition::Local && b == Disposition::Local {
                    Coverage::StructurallyCoveredLocal
                } else {
                    Coverage::StructurallyCoveredNonlocal
                };
                assert_eq!(classify(&graph, &[0], true), expected);
            }
        }
    }

    #[test]
    fn cycles_and_unknowns_do_not_become_proofs() {
        let graph = [
            Node::Routes(vec![1, 2]),
            Node::Routes(vec![0]),
            Node::Terminal(Disposition::Local),
        ];
        assert_eq!(classify(&graph, &[0], true), Coverage::Unknown);
        assert_eq!(classify(&[Node::Unknown], &[0], true), Coverage::Unknown);
    }

    #[test]
    fn validates_inventory_and_edges() {
        let graph = [Node::Terminal(Disposition::Local)];
        assert_eq!(classify(&graph, &[0], false), Coverage::Unknown);
        assert_eq!(classify(&graph, &[], true), Coverage::Unknown);
        assert_eq!(classify(&graph, &[1], true), Coverage::Unknown);
        assert_eq!(
            classify(&[Node::Routes(vec![1])], &[0], true),
            Coverage::Unknown
        );
        assert_eq!(
            classify(&[Node::Routes(vec![])], &[0], true),
            Coverage::Unknown
        );
        assert_eq!(
            classify(&vec![Node::Unknown; 4097], &[0], true),
            Coverage::Unknown
        );
    }

    #[test]
    fn shared_subgraphs_and_multiple_origins() {
        let graph = [
            Node::Routes(vec![2, 2]),
            Node::Routes(vec![2]),
            Node::Terminal(Disposition::Local),
            Node::Terminal(Disposition::Supervised),
        ];
        assert_eq!(
            classify(&graph, &[0, 1, 0], true),
            Coverage::StructurallyCoveredLocal
        );
        assert_eq!(
            classify(&graph, &[0, 3], true),
            Coverage::StructurallyCoveredNonlocal
        );
    }
}

// --- Entry-rooted outcome reference (separate from origin-rooted coverage) ---
// A structural candidate is NOT a feasible path or a discharged obligation.
// An observed recoverable event remains in path history even after a return.
// This graph does not track individual error identities or prove recovery.
#[derive(Clone, Debug)]
pub enum PathNode {
    Step {
        recoverable_event: bool,
        targets: Vec<usize>,
    },
    Return,
    ErrorResponse,
    Propagate,
    Panic,
    Cancelled,
    Pending,
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryKind {
    Callable,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PathCandidates {
    pub happy_return: bool,
    pub return_after_failure: bool,
    pub error_response: bool,
    pub propagated: bool,
    pub panic: bool,
    pub cancelled: bool,
    pub forbidden_escape: bool,
    pub unknown_remainder: bool,
    pub possible_cycle: bool,
}

/// Bounded reachability over (node, recoverable-event-seen).
/// Preserve known candidate flags even if another branch is unknown.
/// None means malformed/budget-exceeding graph, not an empty path inventory.
/// A closed boundary cannot propagate recoverable errors. A Return reached
/// after failure is only a candidate recovery, not proof of handling.
pub fn path_candidates(
    nodes: &[PathNode],
    entry: usize,
    boundary: BoundaryKind,
    inventory_complete: bool,
) -> Option<PathCandidates> {
    const MAX_NODES: usize = 4096;
    const MAX_EDGES: usize = 32768;
    if nodes.is_empty() || nodes.len() > MAX_NODES || entry >= nodes.len() {
        return None;
    }
    let mut edges = 0usize;
    for node in nodes {
        if let PathNode::Step { targets, .. } = node {
            edges = edges.checked_add(targets.len())?;
            if targets.is_empty() || edges > MAX_EDGES || targets.iter().any(|&t| t >= nodes.len())
            {
                return None;
            }
        }
    }
    let mut out = PathCandidates {
        unknown_remainder: !inventory_complete,
        ..Default::default()
    };
    let mut seen = vec![false; nodes.len() * 2];
    let mut indegree = vec![0usize; seen.len()];
    let mut queue = VecDeque::new();
    seen[entry * 2] = true;
    queue.push_back(entry * 2);
    while let Some(s) = queue.pop_front() {
        let failed = s % 2 != 0;
        match &nodes[s / 2] {
            PathNode::Step {
                recoverable_event,
                targets,
            } => {
                let history = usize::from(failed || *recoverable_event);
                for &t in targets {
                    let next = t * 2 + history;
                    indegree[next] += 1;
                    if !seen[next] {
                        seen[next] = true;
                        queue.push_back(next);
                    }
                }
            }
            PathNode::Return if failed => out.return_after_failure = true,
            PathNode::Return => out.happy_return = true,
            PathNode::ErrorResponse if failed => out.error_response = true,
            PathNode::Propagate if failed => match boundary {
                BoundaryKind::Callable => out.propagated = true,
                BoundaryKind::Closed => out.forbidden_escape = true,
            },
            PathNode::Panic => out.panic = true,
            PathNode::Cancelled => out.cancelled = true,
            PathNode::Pending | PathNode::Gap | PathNode::ErrorResponse | PathNode::Propagate => {
                out.unknown_remainder = true
            }
        }
    }
    let count = seen.iter().filter(|&&v| v).count();
    for (s, &v) in seen.iter().enumerate() {
        if v && indegree[s] == 0 {
            queue.push_back(s);
        }
    }
    let mut removed = 0;
    while let Some(s) = queue.pop_front() {
        removed += 1;
        if let PathNode::Step {
            recoverable_event,
            targets,
        } = &nodes[s / 2]
        {
            let history = usize::from(s % 2 != 0 || *recoverable_event);
            for &t in targets {
                let next = t * 2 + history;
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    queue.push_back(next);
                }
            }
        }
    }
    out.possible_cycle = removed != count;
    out.unknown_remainder |= out.possible_cycle;
    Some(out)
}

#[cfg(test)]
mod path_candidate_tests {
    use super::*;
    fn step(failure: bool, targets: &[usize]) -> PathNode {
        PathNode::Step {
            recoverable_event: failure,
            targets: targets.to_vec(),
        }
    }

    #[test]
    fn same_return_retains_both_histories() {
        let g = [step(false, &[1, 2]), step(true, &[2]), PathNode::Return];
        let r = path_candidates(&g, 0, BoundaryKind::Closed, true).unwrap();
        assert!(r.happy_return && r.return_after_failure);
        assert!(!r.unknown_remainder && !r.forbidden_escape);
    }

    #[test]
    fn gap_does_not_hide_escape_or_panic() {
        let g = [
            step(true, &[1, 2, 3]),
            PathNode::Propagate,
            PathNode::Gap,
            PathNode::Panic,
        ];
        let closed = path_candidates(&g, 0, BoundaryKind::Closed, false).unwrap();
        assert!(closed.forbidden_escape && closed.unknown_remainder && closed.panic);
        assert!(!closed.propagated && !closed.happy_return);
        let open = path_candidates(&g, 0, BoundaryKind::Callable, false).unwrap();
        assert!(open.propagated && !open.forbidden_escape);
    }

    #[test]
    fn reachable_cycle_and_terminal_are_both_retained() {
        let g = [step(false, &[1, 2]), step(true, &[1, 2]), PathNode::Return];
        let r = path_candidates(&g, 0, BoundaryKind::Closed, true).unwrap();
        assert!(
            r.possible_cycle && r.unknown_remainder && r.happy_return && r.return_after_failure
        );
        let g = [PathNode::Return, step(true, &[1])];
        assert!(
            !path_candidates(&g, 0, BoundaryKind::Closed, true)
                .unwrap()
                .possible_cycle
        );
    }

    #[test]
    fn malformed_and_missing_history_fail_closed() {
        assert!(path_candidates(&[step(false, &[1])], 0, BoundaryKind::Closed, true).is_none());
        assert!(path_candidates(&[step(false, &[])], 0, BoundaryKind::Closed, true).is_none());
        assert!(path_candidates(&[], 0, BoundaryKind::Closed, true).is_none());
        assert!(
            path_candidates(&vec![PathNode::Gap; 4097], 0, BoundaryKind::Closed, true).is_none()
        );
        for node in [
            PathNode::Propagate,
            PathNode::ErrorResponse,
            PathNode::Pending,
        ] {
            let r = path_candidates(&[node], 0, BoundaryKind::Closed, true).unwrap();
            assert!(
                r.unknown_remainder && !r.happy_return && !r.error_response && !r.forbidden_escape
            );
        }
    }

    #[test]
    fn exhaustive_shared_terminal_histories() {
        let terminals = [
            PathNode::Return,
            PathNode::ErrorResponse,
            PathNode::Propagate,
            PathNode::Panic,
            PathNode::Cancelled,
            PathNode::Pending,
            PathNode::Gap,
        ];
        for a in &terminals {
            for b in &terminals {
                for fail_left in [false, true] {
                    for fail_right in [false, true] {
                        for boundary in [BoundaryKind::Callable, BoundaryKind::Closed] {
                            for complete in [false, true] {
                                let g = [
                                    step(false, &[1, 2]),
                                    step(fail_left, &[3]),
                                    step(fail_right, &[4]),
                                    a.clone(),
                                    b.clone(),
                                ];
                                let r = path_candidates(&g, 0, boundary, complete).unwrap();
                                let mut expected = PathCandidates {
                                    unknown_remainder: !complete,
                                    ..Default::default()
                                };
                                for (node, failed) in [(a, fail_left), (b, fail_right)] {
                                    match (node, failed) {
                                        (PathNode::Return, false) => expected.happy_return = true,
                                        (PathNode::Return, true) => {
                                            expected.return_after_failure = true
                                        }
                                        (PathNode::ErrorResponse, true) => {
                                            expected.error_response = true
                                        }
                                        (PathNode::Propagate, true)
                                            if boundary == BoundaryKind::Closed =>
                                        {
                                            expected.forbidden_escape = true
                                        }
                                        (PathNode::Propagate, true) => expected.propagated = true,
                                        (PathNode::Panic, _) => expected.panic = true,
                                        (PathNode::Cancelled, _) => expected.cancelled = true,
                                        _ => expected.unknown_remainder = true,
                                    }
                                }
                                assert_eq!(r, expected);
                            }
                        }
                    }
                }
            }
        }
    }
}

// --- Partial, entry-rooted path interchange, bound to the call inventory ---
// This is not facts-v1, a compiler attestation, or a complete typed CFG.
// Event tags preserve their channel; nominal payload/obligation identities,
// guards, dynamic contexts and actual compiler correspondence are future work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoverableEvent {
    Throw,
    Raise,
    Err,
}

#[derive(Clone, Debug)]
pub struct PartialPathInventory {
    graph_sha256: String,
    wire_sha256: String,
    root: crate::error_site_sidecar::SiteKey,
    boundary: BoundaryKind,
    nodes: Vec<PathNode>,
    events: Vec<Option<RecoverableEvent>>,
}

fn canonical_path_number(s: &str, max: usize) -> Result<usize, String> {
    if s.is_empty()
        || s.len() > 5
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return Err("noncanonical path integer".into());
    }
    let n = s
        .parse::<usize>()
        .map_err(|_| "invalid path integer".to_string())?;
    if n > max {
        return Err("path integer budget".into());
    }
    Ok(n)
}

impl PartialPathInventory {
    /// Exact call graph, lexical declaration root and independently expected
    /// boundary must match. The caller's expected boundary is not authenticated
    /// compiler evidence. Node 0 is the sole modeled entry.
    pub fn decode(
        wire: &[u8],
        graph: &crate::error_call_sidecar::CallInventory,
        root: &crate::error_site_sidecar::SiteKey,
        boundary: BoundaryKind,
    ) -> Result<Self, String> {
        const MAX_NODES: usize = 4096;
        const MAX_EDGES: usize = 32768;
        if wire.len() > 512 * 1024 || !wire.is_ascii() {
            return Err("path wire budget or encoding".into());
        }
        // Validate the exact root via the existing snapshot-qualified API.
        graph.may_origins(root, graph.graph_sha256())?;
        let body = std::str::from_utf8(wire).map_err(|_| "invalid path wire".to_string())?;
        let mut lines = body
            .strip_suffix('\n')
            .ok_or("missing path newline")?
            .split('\n');
        let header = lines.next().ok_or("missing path header")?;
        if header.len() > 128 {
            return Err("path header budget".into());
        }
        let boundary_label = match boundary {
            BoundaryKind::Callable => "CALLABLE",
            BoundaryKind::Closed => "CLOSED",
        };
        let expected = format!(
            "atto-path-outcomes-v1\t{}\t{}\t{}\t{}\tPARTIAL",
            graph.graph_sha256(),
            root.module,
            root.declaration,
            boundary_label
        );
        if header != expected {
            return Err("path header mismatch".into());
        }
        let mut nodes = Vec::new();
        let mut events = Vec::new();
        let mut edges = 0usize;
        loop {
            let line = lines.next().ok_or("missing path footer")?;
            if line.len() > 24 * 1024 {
                return Err("path line budget".into());
            }
            let fields: Vec<_> = line.split('\t').collect();
            match fields.as_slice() {
                ["Z", n, e] => {
                    if canonical_path_number(n, MAX_NODES)? != nodes.len()
                        || canonical_path_number(e, MAX_EDGES)? != edges
                        || nodes.is_empty()
                        || lines.next().is_some()
                    {
                        return Err("incorrect path footer".into());
                    }
                    break;
                }
                ["N", id, kind, rest @ ..] => {
                    if nodes.len() == MAX_NODES
                        || canonical_path_number(id, MAX_NODES - 1)? != nodes.len()
                    {
                        return Err("unordered or excessive path nodes".into());
                    }
                    let event = match *kind {
                        "THROW" => Some(RecoverableEvent::Throw),
                        "RAISE" => Some(RecoverableEvent::Raise),
                        "ERR" => Some(RecoverableEvent::Err),
                        _ => None,
                    };
                    let node = if *kind == "STEP" || event.is_some() {
                        if rest.is_empty() {
                            return Err("empty path transition".into());
                        }
                        edges = edges.checked_add(rest.len()).ok_or("path edge overflow")?;
                        if edges > MAX_EDGES {
                            return Err("path edge budget".into());
                        }
                        let mut targets = Vec::with_capacity(rest.len());
                        for target in rest {
                            let n = canonical_path_number(target, MAX_NODES - 1)?;
                            if targets.last().is_some_and(|&p| p >= n) {
                                return Err("unordered or duplicate path edge".into());
                            }
                            targets.push(n);
                        }
                        PathNode::Step {
                            recoverable_event: event.is_some(),
                            targets,
                        }
                    } else {
                        if !rest.is_empty() {
                            return Err("terminal path node has edges".into());
                        }
                        match *kind {
                            "RETURN" => PathNode::Return,
                            "ERROR_RESPONSE" => PathNode::ErrorResponse,
                            "PROPAGATE" => PathNode::Propagate,
                            "PANIC" => PathNode::Panic,
                            "CANCEL" => PathNode::Cancelled,
                            "PENDING" => PathNode::Pending,
                            "GAP" => PathNode::Gap,
                            _ => return Err("unknown path node kind".into()),
                        }
                    };
                    nodes.push(node);
                    events.push(event);
                }
                _ => return Err("unknown path record".into()),
            }
        }
        // Independently validates all endpoints, even on unreachable nodes.
        path_candidates(&nodes, 0, boundary, false).ok_or("malformed path graph")?;
        Ok(Self {
            graph_sha256: graph.graph_sha256().to_owned(),
            wire_sha256: crate::update::hex_sha256(wire),
            root: root.clone(),
            boundary,
            nodes,
            events,
        })
    }
    pub fn graph_sha256(&self) -> &str {
        &self.graph_sha256
    }
    pub fn wire_sha256(&self) -> &str {
        &self.wire_sha256
    }
    pub fn root(&self) -> &crate::error_site_sidecar::SiteKey {
        &self.root
    }
    pub fn boundary(&self) -> BoundaryKind {
        self.boundary
    }
    pub fn events(&self) -> &[Option<RecoverableEvent>] {
        &self.events
    }
    // Reuse the already admitted topology; child analyses must not supply replacement edges.
    pub(crate) fn nodes(&self) -> &[PathNode] {
        &self.nodes
    }
    pub fn complete(&self) -> bool {
        false
    }
    pub fn proof_available(&self) -> bool {
        false
    }
    /// No wire-provided claim may upgrade completeness or feasibility.
    pub fn candidates(&self) -> Result<PathCandidates, String> {
        path_candidates(&self.nodes, 0, self.boundary, false)
            .ok_or_else(|| "invalid decoded path graph".into())
    }
}

#[cfg(test)]
mod path_inventory_tests {
    use super::*;
    use crate::error_call_sidecar::CallInventory;
    use crate::error_site_sidecar::Profile;
    fn graph() -> CallInventory {
        CallInventory::decode(
            include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv"),
            include_bytes!("../tests/fixtures/error-calls-v1.tsv"),
            b"fixture\n",
            "src/calls.atto",
            Profile::Compatibility,
        )
        .unwrap()
    }
    fn wire(g: &CallInventory, body: &str) -> String {
        format!(
            "atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\n{}",
            g.graph_sha256(),
            body
        )
    }
    const BODY: &str = "N\t0\tSTEP\t1\t2\t3\t4\nN\t1\tRETURN\nN\t2\tTHROW\t1\nN\t3\tRAISE\t5\nN\t4\tERR\t6\nN\t5\tPROPAGATE\nN\t6\tPANIC\nZ\t7\t7\n";
    #[test]
    fn partial_wire_keeps_events_and_both_return_histories() {
        let g = graph();
        let root = g.lexical().sites()[0].key.clone();
        let w = wire(&g, BODY);
        let inv =
            PartialPathInventory::decode(w.as_bytes(), &g, &root, BoundaryKind::Closed).unwrap();
        let r = inv.candidates().unwrap();
        assert!(r.happy_return && r.return_after_failure && r.forbidden_escape && r.panic);
        assert!(r.unknown_remainder && !r.propagated);
        assert!(!inv.complete() && !inv.proof_available());
        assert_eq!(
            inv.events()[2..5],
            [
                Some(RecoverableEvent::Throw),
                Some(RecoverableEvent::Raise),
                Some(RecoverableEvent::Err)
            ]
        );
        assert_eq!(inv.wire_sha256(), crate::update::hex_sha256(w.as_bytes()));
    }

    #[test]
    fn stale_root_graph_boundary_and_complete_claim_reject() {
        let g = graph();
        let root = g.lexical().sites()[0].key.clone();
        let w = wire(&g, BODY);
        let mut wrong = root.clone();
        wrong.snapshot = "0".repeat(64);
        assert!(
            PartialPathInventory::decode(w.as_bytes(), &g, &wrong, BoundaryKind::Closed).is_err()
        );
        assert!(
            PartialPathInventory::decode(w.as_bytes(), &g, &root, BoundaryKind::Callable).is_err()
        );
        for bad in [
            w.replace(g.graph_sha256(), &"0".repeat(64)),
            w.replace("PARTIAL", "COMPLETE"),
            w.replace("\t0\t0\tCLOSED", "\t0\t1\tCLOSED"),
        ] {
            assert!(
                PartialPathInventory::decode(bad.as_bytes(), &g, &root, BoundaryKind::Closed)
                    .is_err()
            );
        }
    }

    #[test]
    fn canonical_wire_rejects_malformed_graphs() {
        let g = graph();
        let root = g.lexical().sites()[0].key.clone();
        let w = wire(&g, BODY);
        for bad in [
            w.replace("N\t0\t", "N\t00\t"),
            w.replace("STEP\t1\t2", "STEP\t2\t1"),
            w.replace("STEP\t1\t2", "STEP\t1\t1"),
            w.replace("THROW\t1", "THROW\t99"),
            w.replace("THROW\t1", "THROW"),
            w.replace("RETURN\n", "RETURN\t0\n"),
            w.replace("ERR\t6", "UNKNOWN\t6"),
            w.replace("Z\t7\t7", "Z\t7\t6"),
            w.replace("Z\t7\t7", "Z\t6\t7"),
            w.trim_end().to_owned(),
            format!("{w}Z\t0\t0\n"),
            w.replace("\n", "\r\n"),
        ] {
            assert!(
                PartialPathInventory::decode(bad.as_bytes(), &g, &root, BoundaryKind::Closed)
                    .is_err(),
                "{bad}"
            );
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathWitness {
    pub outcome: &'static str,
    pub terminal_node: usize,
    pub failure_seen: bool,
    pub node_count: usize,
    /// None if the shortest structural witness exceeds the display budget.
    pub nodes: Option<Vec<usize>>,
}

impl PartialPathInventory {
    /// One shortest structural witness per (terminal outcome, failure history).
    /// No path feasibility, liveness or error-discharge claim. The product
    /// state, not just the node, determines visited identity. Never return a
    /// truncated prefix as if it reached the reported terminal.
    pub fn witnesses(&self, max_nodes: usize) -> Result<Vec<PathWitness>, String> {
        if !(1..=128).contains(&max_nodes) {
            return Err("path witness display budget".into());
        }
        let mut predecessor = vec![None; self.nodes.len() * 2];
        let mut seen = vec![false; predecessor.len()];
        let mut queue = VecDeque::from([0usize]);
        let mut emitted = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        seen[0] = true;
        while let Some(s) = queue.pop_front() {
            let failed = s % 2 != 0;
            let id = s / 2;
            let label = match &self.nodes[id] {
                PathNode::Step {
                    recoverable_event,
                    targets,
                } => {
                    let history = usize::from(failed || *recoverable_event);
                    for &target in targets {
                        let next = target * 2 + history;
                        if !seen[next] {
                            seen[next] = true;
                            predecessor[next] = Some(s);
                            queue.push_back(next);
                        }
                    }
                    continue;
                }
                PathNode::Return if failed => "RETURN_AFTER_FAILURE",
                PathNode::Return => "HAPPY_RETURN",
                PathNode::ErrorResponse if failed => "ERROR_RESPONSE",
                PathNode::Propagate if failed && self.boundary == BoundaryKind::Closed => {
                    "FORBIDDEN_ESCAPE"
                }
                PathNode::Propagate if failed => "PROPAGATED",
                PathNode::Panic => "PANIC",
                PathNode::Cancelled => "CANCELLED",
                PathNode::Pending => "PENDING",
                _ => "GAP",
            };
            if !emitted.insert((label, failed)) {
                continue;
            }
            let mut current = s;
            let mut count = 1;
            let mut nodes = vec![id];
            while let Some(prior) = predecessor[current] {
                count += 1;
                if count <= max_nodes {
                    nodes.push(prior / 2);
                }
                current = prior;
            }
            let nodes = if count <= max_nodes {
                nodes.reverse();
                Some(nodes)
            } else {
                None
            };
            out.push(PathWitness {
                outcome: label,
                terminal_node: id,
                failure_seen: failed,
                node_count: count,
                nodes,
            });
        }
        out.sort_by_key(|w| (w.outcome, w.failure_seen));
        Ok(out)
    }
}

#[cfg(test)]
mod path_witness_tests {
    use super::*;
    #[test]
    fn witnesses_keep_histories_and_do_not_fake_truncated_completion() {
        let inv = PartialPathInventory {
            graph_sha256: String::new(),
            wire_sha256: String::new(),
            root: crate::error_site_sidecar::SiteKey {
                snapshot: String::new(),
                module: 0,
                declaration: 0,
                node: 0,
            },
            boundary: BoundaryKind::Closed,
            nodes: vec![
                PathNode::Step {
                    recoverable_event: false,
                    targets: vec![1, 2],
                },
                PathNode::Return,
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![1, 3],
                },
                PathNode::Propagate,
            ],
            events: vec![None, None, Some(RecoverableEvent::Throw), None],
        };
        let w = inv.witnesses(128).unwrap();
        assert_eq!(w.len(), 3);
        assert_eq!(
            w.iter()
                .find(|w| w.outcome == "HAPPY_RETURN")
                .unwrap()
                .nodes,
            Some(vec![0, 1])
        );
        assert_eq!(
            w.iter()
                .find(|w| w.outcome == "RETURN_AFTER_FAILURE")
                .unwrap()
                .nodes,
            Some(vec![0, 2, 1])
        );
        assert_eq!(
            w.iter()
                .find(|w| w.outcome == "FORBIDDEN_ESCAPE")
                .unwrap()
                .nodes,
            Some(vec![0, 2, 3])
        );
        let w = inv.witnesses(2).unwrap();
        assert_eq!(
            w.iter()
                .find(|w| w.outcome == "RETURN_AFTER_FAILURE")
                .unwrap()
                .nodes,
            None
        );
        assert_eq!(
            w.iter()
                .find(|w| w.outcome == "RETURN_AFTER_FAILURE")
                .unwrap()
                .node_count,
            3
        );
        assert!(inv.witnesses(0).is_err() && inv.witnesses(129).is_err());
    }
}

/// Bounded structural outcome with the set of recoverable channels encountered.
/// A set does not encode event order, multiplicity or discharge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelOutcome {
    pub outcome: &'static str,
    pub channels: u8,
    pub terminal_node: usize,
    pub node_count: usize,
    pub nodes: Option<Vec<usize>>,
}

impl PartialPathInventory {
    /// Preserve all reachable channel-set/outcome combinations, independently
    /// of the existing coarse failure-history witness API. Eight states per
    /// node, bounded by the already validated wire limits.
    pub fn channel_witnesses(&self, max_nodes: usize) -> Result<Vec<ChannelOutcome>, String> {
        if !(1..=128).contains(&max_nodes) {
            return Err("path witness display budget".into());
        }
        let mut predecessor = vec![None; self.nodes.len() * 8];
        let mut seen = vec![false; predecessor.len()];
        let mut queue = VecDeque::from([0usize]);
        let mut emitted = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        seen[0] = true;
        while let Some(s) = queue.pop_front() {
            let mask = (s % 8) as u8;
            let id = s / 8;
            let outcome = match &self.nodes[id] {
                PathNode::Step { targets, .. } => {
                    let bit = match self.events[id] {
                        None => 0,
                        Some(RecoverableEvent::Throw) => 1,
                        Some(RecoverableEvent::Raise) => 2,
                        Some(RecoverableEvent::Err) => 4,
                    };
                    for &target in targets {
                        let next = target * 8 + usize::from(mask | bit);
                        if !seen[next] {
                            seen[next] = true;
                            predecessor[next] = Some(s);
                            queue.push_back(next);
                        }
                    }
                    continue;
                }
                PathNode::Return if mask != 0 => "RETURN_AFTER_FAILURE",
                PathNode::Return => "HAPPY_RETURN",
                PathNode::ErrorResponse if mask != 0 => "ERROR_RESPONSE",
                PathNode::Propagate if mask != 0 && self.boundary == BoundaryKind::Closed => {
                    "FORBIDDEN_ESCAPE"
                }
                PathNode::Propagate if mask != 0 => "PROPAGATED",
                PathNode::Panic => "PANIC",
                PathNode::Cancelled => "CANCELLED",
                PathNode::Pending => "PENDING",
                _ => "GAP",
            };
            if !emitted.insert((outcome, mask)) {
                continue;
            }
            let mut current = s;
            let mut count = 1;
            let mut nodes = vec![id];
            while let Some(prior) = predecessor[current] {
                count += 1;
                if count <= max_nodes {
                    nodes.push(prior / 8);
                }
                current = prior;
            }
            let nodes = if count <= max_nodes {
                nodes.reverse();
                Some(nodes)
            } else {
                None
            };
            out.push(ChannelOutcome {
                outcome,
                channels: mask,
                terminal_node: id,
                node_count: count,
                nodes,
            });
        }
        out.sort_by_key(|w| (w.outcome, w.channels));
        Ok(out)
    }
}

#[cfg(test)]
mod channel_witness_tests {
    use super::*;
    #[test]
    fn distinguish_channels_at_shared_terminal_and_keep_combined_history() {
        let inv = PartialPathInventory {
            graph_sha256: String::new(),
            wire_sha256: String::new(),
            root: crate::error_site_sidecar::SiteKey {
                snapshot: String::new(),
                module: 0,
                declaration: 0,
                node: 0,
            },
            boundary: BoundaryKind::Closed,
            nodes: vec![
                PathNode::Step {
                    recoverable_event: false,
                    targets: vec![1, 2, 3, 4],
                },
                PathNode::Return,
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![1, 3],
                },
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![1, 4],
                },
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![1, 2],
                },
            ],
            events: vec![
                None,
                None,
                Some(RecoverableEvent::Throw),
                Some(RecoverableEvent::Raise),
                Some(RecoverableEvent::Err),
            ],
        };
        let w = inv.channel_witnesses(128).unwrap();
        assert_eq!(w.len(), 8);
        for mask in 0..8 {
            let item = w.iter().find(|x| x.channels == mask).unwrap();
            assert_eq!(item.terminal_node, 1);
            assert_eq!(
                item.outcome,
                if mask == 0 {
                    "HAPPY_RETURN"
                } else {
                    "RETURN_AFTER_FAILURE"
                }
            );
            let nodes = item.nodes.as_ref().unwrap();
            let observed = nodes.iter().fold(0, |m, &n| {
                m | match inv.events[n] {
                    None => 0,
                    Some(RecoverableEvent::Throw) => 1,
                    Some(RecoverableEvent::Raise) => 2,
                    Some(RecoverableEvent::Err) => 4,
                }
            });
            assert_eq!(observed, mask);
        }
        let short = inv.channel_witnesses(2).unwrap();
        assert!(short
            .iter()
            .filter(|x| x.channels != 0)
            .all(|x| x.nodes.is_none()));
        assert!(inv.channel_witnesses(0).is_err());
    }
}

#[cfg(test)]
mod exhaustive_channel_reference {
    use super::*;
    #[test]
    fn all_three_node_graphs_match_independent_distance_relaxation() {
        use std::collections::BTreeMap;
        let mut choices = Vec::new();
        for event in [
            None,
            Some(RecoverableEvent::Throw),
            Some(RecoverableEvent::Raise),
            Some(RecoverableEvent::Err),
        ] {
            for bits in 1..8 {
                choices.push((
                    PathNode::Step {
                        recoverable_event: event.is_some(),
                        targets: (0..3).filter(|i| bits & (1 << i) != 0).collect(),
                    },
                    event,
                ));
            }
        }
        for terminal in [PathNode::Return, PathNode::Propagate, PathNode::Panic] {
            choices.push((terminal, None));
        }
        let mut graphs = 0;
        let mut witness_checks = 0;
        for a in &choices {
            for b in &choices {
                for c in &choices {
                    for boundary in [BoundaryKind::Callable, BoundaryKind::Closed] {
                        let inv = PartialPathInventory {
                            graph_sha256: String::new(),
                            wire_sha256: String::new(),
                            root: crate::error_site_sidecar::SiteKey {
                                snapshot: String::new(),
                                module: 0,
                                declaration: 0,
                                node: 0,
                            },
                            boundary,
                            nodes: vec![a.0.clone(), b.0.clone(), c.0.clone()],
                            events: vec![a.1, b.1, c.1],
                        };
                        let mut dist = [usize::MAX; 24];
                        dist[0] = 1;
                        // Independent fixed-point relaxation, not a BFS or predecessor walk.
                        for _ in 0..24 {
                            let mut changed = false;
                            for (id, node) in inv.nodes.iter().enumerate() {
                                let PathNode::Step { targets, .. } = node else {
                                    continue;
                                };
                                let bit = match inv.events[id] {
                                    None => 0,
                                    Some(RecoverableEvent::Throw) => 1,
                                    Some(RecoverableEvent::Raise) => 2,
                                    Some(RecoverableEvent::Err) => 4,
                                };
                                for mask in 0..8 {
                                    let d = dist[id * 8 + mask];
                                    if d == usize::MAX {
                                        continue;
                                    }
                                    for &target in targets {
                                        let t = target * 8 + (mask | bit);
                                        if d + 1 < dist[t] {
                                            dist[t] = d + 1;
                                            changed = true;
                                        }
                                    }
                                }
                            }
                            if !changed {
                                break;
                            }
                        }
                        let mut expected = BTreeMap::new();
                        for (id, node) in inv.nodes.iter().enumerate() {
                            for mask in 0..8 {
                                let d = dist[id * 8 + mask];
                                if d == usize::MAX {
                                    continue;
                                }
                                let label = match node {
                                    PathNode::Step { .. } => continue,
                                    PathNode::Return => {
                                        if mask == 0 {
                                            "HAPPY_RETURN"
                                        } else {
                                            "RETURN_AFTER_FAILURE"
                                        }
                                    }
                                    PathNode::Propagate => {
                                        if mask == 0 {
                                            "GAP"
                                        } else if boundary == BoundaryKind::Closed {
                                            "FORBIDDEN_ESCAPE"
                                        } else {
                                            "PROPAGATED"
                                        }
                                    }
                                    PathNode::Panic => "PANIC",
                                    _ => unreachable!(),
                                };
                                let entry =
                                    expected.entry((label, mask as u8)).or_insert(usize::MAX);
                                *entry = (*entry).min(d);
                            }
                        }
                        let observed = inv.channel_witnesses(128).unwrap();
                        assert_eq!(observed.len(), expected.len());
                        for w in observed {
                            assert_eq!(Some(&w.node_count), expected.get(&(w.outcome, w.channels)));
                            let path = w.nodes.unwrap();
                            assert_eq!(path.first(), Some(&0));
                            assert_eq!(path.last(), Some(&w.terminal_node));
                            let mut mask = 0u8;
                            for edge in path.windows(2) {
                                let PathNode::Step { targets, .. } = &inv.nodes[edge[0]] else {
                                    panic!("nonterminal witness edge");
                                };
                                assert!(targets.contains(&edge[1]));
                                mask |= match inv.events[edge[0]] {
                                    None => 0,
                                    Some(RecoverableEvent::Throw) => 1,
                                    Some(RecoverableEvent::Raise) => 2,
                                    Some(RecoverableEvent::Err) => 4,
                                };
                            }
                            assert_eq!(mask, w.channels);
                            witness_checks += 1;
                        }
                        graphs += 1;
                    }
                }
            }
        }
        assert_eq!(graphs, 59582);
        assert_eq!(witness_checks, 14502);
    }
}

/// Per-event structural history. The event ID is local to the path wire digest.
/// It is not a nominal error type, an invocation or a discharged obligation.
impl PartialPathInventory {
    pub fn event_witnesses(
        &self,
        event_node: usize,
        max_nodes: usize,
    ) -> Result<Vec<ChannelOutcome>, String> {
        if !(1..=128).contains(&max_nodes) {
            return Err("path witness display budget".into());
        }
        if self.events.get(event_node).copied().flatten().is_none() {
            return Err("unknown recoverable event node".into());
        }
        // Two bits: any recoverable event, selected event. The latter implies
        // the former. A distinct event on the same channel cannot set bit 1.
        let mut seen = vec![false; self.nodes.len() * 4];
        let mut predecessor = vec![None; seen.len()];
        let mut queue = VecDeque::from([0usize]);
        let mut emitted = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        seen[0] = true;
        while let Some(s) = queue.pop_front() {
            let history = s % 4;
            let id = s / 4;
            let outcome = match &self.nodes[id] {
                PathNode::Step { targets, .. } => {
                    let next_history = history
                        | usize::from(self.events[id].is_some())
                        | if id == event_node { 2 } else { 0 };
                    for &target in targets {
                        let next = target * 4 + next_history;
                        if !seen[next] {
                            seen[next] = true;
                            predecessor[next] = Some(s);
                            queue.push_back(next);
                        }
                    }
                    continue;
                }
                PathNode::Return if history & 1 != 0 => "RETURN_AFTER_FAILURE",
                PathNode::Return => "HAPPY_RETURN",
                PathNode::ErrorResponse if history & 1 != 0 => "ERROR_RESPONSE",
                PathNode::Propagate
                    if history & 1 != 0 && self.boundary == BoundaryKind::Closed =>
                {
                    "FORBIDDEN_ESCAPE"
                }
                PathNode::Propagate if history & 1 != 0 => "PROPAGATED",
                PathNode::Panic => "PANIC",
                PathNode::Cancelled => "CANCELLED",
                PathNode::Pending => "PENDING",
                _ => "GAP",
            };
            // Only paths which encounter the selected event are returned.
            if history & 2 == 0 || !emitted.insert(outcome) {
                continue;
            }
            let mut current = s;
            let mut count = 1;
            let mut nodes = vec![id];
            while let Some(prior) = predecessor[current] {
                count += 1;
                if count <= max_nodes {
                    nodes.push(prior / 4);
                }
                current = prior;
            }
            let nodes = if count <= max_nodes {
                nodes.reverse();
                Some(nodes)
            } else {
                None
            };
            let channel = match self.events[event_node] {
                Some(RecoverableEvent::Throw) => 1,
                Some(RecoverableEvent::Raise) => 2,
                Some(RecoverableEvent::Err) => 4,
                None => unreachable!("validated event"),
            };
            out.push(ChannelOutcome {
                outcome,
                channels: channel,
                terminal_node: id,
                node_count: count,
                nodes,
            });
        }
        out.sort_by_key(|w| w.outcome);
        Ok(out)
    }
}

#[cfg(test)]
mod event_witness_tests {
    use super::*;
    #[test]
    fn same_channel_events_have_distinct_outcomes() {
        let inv = PartialPathInventory {
            graph_sha256: String::new(),
            wire_sha256: String::new(),
            root: crate::error_site_sidecar::SiteKey {
                snapshot: String::new(),
                module: 0,
                declaration: 0,
                node: 0,
            },
            boundary: BoundaryKind::Closed,
            nodes: vec![
                PathNode::Step {
                    recoverable_event: false,
                    targets: vec![1, 2, 5],
                },
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![3],
                },
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![4],
                },
                PathNode::Return,
                PathNode::Propagate,
                PathNode::Return,
                PathNode::Step {
                    recoverable_event: true,
                    targets: vec![4],
                },
            ],
            events: vec![
                None,
                Some(RecoverableEvent::Throw),
                Some(RecoverableEvent::Throw),
                None,
                None,
                None,
                Some(RecoverableEvent::Throw),
            ],
        };
        let a = inv.event_witnesses(1, 128).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].outcome, "RETURN_AFTER_FAILURE");
        assert_eq!(a[0].nodes, Some(vec![0, 1, 3]));
        let b = inv.event_witnesses(2, 128).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].outcome, "FORBIDDEN_ESCAPE");
        assert_eq!(b[0].nodes, Some(vec![0, 2, 4]));
        assert_eq!(inv.event_witnesses(2, 2).unwrap()[0].nodes, None);
        assert!(inv.event_witnesses(6, 128).unwrap().is_empty());
        assert!(inv.event_witnesses(0, 128).is_err());
        assert!(inv.event_witnesses(7, 128).is_err());
    }
}
