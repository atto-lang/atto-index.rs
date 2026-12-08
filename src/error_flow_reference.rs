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
                let graph = [Node::Routes(vec![1, 2]), Node::Terminal(a), Node::Terminal(b)];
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
        assert_eq!(classify(&[Node::Routes(vec![1])], &[0], true), Coverage::Unknown);
        assert_eq!(classify(&[Node::Routes(vec![])], &[0], true), Coverage::Unknown);
        assert_eq!(classify(&vec![Node::Unknown; 4097], &[0], true), Coverage::Unknown);
    }

    #[test]
    fn shared_subgraphs_and_multiple_origins() {
        let graph = [
            Node::Routes(vec![2, 2]),
            Node::Routes(vec![2]),
            Node::Terminal(Disposition::Local),
            Node::Terminal(Disposition::Supervised),
        ];
        assert_eq!(classify(&graph, &[0, 1, 0], true), Coverage::StructurallyCoveredLocal);
        assert_eq!(classify(&graph, &[0, 3], true), Coverage::StructurallyCoveredNonlocal);
    }
}

// --- Entry-rooted outcome reference (separate from origin-rooted coverage) ---
// A structural candidate is NOT a feasible path or a discharged obligation.
// An observed recoverable event remains in path history even after a return.
// This graph does not track individual error identities or prove recovery.
#[derive(Clone, Debug)]
pub enum PathNode {
    Step { recoverable_event: bool, targets: Vec<usize> },
    Return,
    ErrorResponse,
    Propagate,
    Panic,
    Cancelled,
    Pending,
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryKind { Callable, Closed }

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
    nodes: &[PathNode], entry: usize, boundary: BoundaryKind, inventory_complete: bool,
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
            if targets.is_empty() || edges > MAX_EDGES ||
                targets.iter().any(|&t| t >= nodes.len()) {
                return None;
            }
        }
    }
    let mut out = PathCandidates { unknown_remainder: !inventory_complete, ..Default::default() };
    let mut seen = vec![false; nodes.len() * 2];
    let mut indegree = vec![0usize; seen.len()];
    let mut queue = VecDeque::new();
    seen[entry * 2] = true;
    queue.push_back(entry * 2);
    while let Some(s) = queue.pop_front() {
        let failed = s % 2 != 0;
        match &nodes[s / 2] {
            PathNode::Step { recoverable_event, targets } => {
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
            PathNode::Propagate if failed => {
                match boundary {
                    BoundaryKind::Callable => out.propagated = true,
                    BoundaryKind::Closed => out.forbidden_escape = true,
                }
            }
            PathNode::Panic => out.panic = true,
            PathNode::Cancelled => out.cancelled = true,
            PathNode::Pending | PathNode::Gap | PathNode::ErrorResponse | PathNode::Propagate =>
                out.unknown_remainder = true,
        }
    }
    let count = seen.iter().filter(|&&v| v).count();
    for (s, &v) in seen.iter().enumerate() {
        if v && indegree[s] == 0 { queue.push_back(s); }
    }
    let mut removed = 0;
    while let Some(s) = queue.pop_front() {
        removed += 1;
        if let PathNode::Step { recoverable_event, targets } = &nodes[s / 2] {
            let history = usize::from(s % 2 != 0 || *recoverable_event);
            for &t in targets {
                let next = t * 2 + history;
                indegree[next] -= 1;
                if indegree[next] == 0 { queue.push_back(next); }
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
        PathNode::Step { recoverable_event: failure, targets: targets.to_vec() }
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
        let g = [step(true, &[1, 2, 3]), PathNode::Propagate, PathNode::Gap, PathNode::Panic];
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
        assert!(r.possible_cycle && r.unknown_remainder && r.happy_return && r.return_after_failure);
        let g = [PathNode::Return, step(true, &[1])];
        assert!(!path_candidates(&g, 0, BoundaryKind::Closed, true).unwrap().possible_cycle);
    }

    #[test]
    fn malformed_and_missing_history_fail_closed() {
        assert!(path_candidates(&[step(false, &[1])], 0, BoundaryKind::Closed, true).is_none());
        assert!(path_candidates(&[step(false, &[])], 0, BoundaryKind::Closed, true).is_none());
        assert!(path_candidates(&[], 0, BoundaryKind::Closed, true).is_none());
        assert!(path_candidates(&vec![PathNode::Gap; 4097], 0, BoundaryKind::Closed, true).is_none());
        for node in [PathNode::Propagate, PathNode::ErrorResponse, PathNode::Pending] {
            let r = path_candidates(&[node], 0, BoundaryKind::Closed, true).unwrap();
            assert!(r.unknown_remainder && !r.happy_return && !r.error_response && !r.forbidden_escape);
        }
    }

    #[test]
    fn exhaustive_shared_terminal_histories() {
        let terminals = [PathNode::Return, PathNode::ErrorResponse, PathNode::Propagate,
            PathNode::Panic, PathNode::Cancelled, PathNode::Pending, PathNode::Gap];
        for a in &terminals {
            for b in &terminals {
                for fail_left in [false, true] {
                    for fail_right in [false, true] {
                        for boundary in [BoundaryKind::Callable, BoundaryKind::Closed] {
                            for complete in [false, true] {
                                let g = [step(false, &[1, 2]), step(fail_left, &[3]),
                                    step(fail_right, &[4]), a.clone(), b.clone()];
                                let r = path_candidates(&g, 0, boundary, complete).unwrap();
                                let mut expected = PathCandidates {
                                    unknown_remainder: !complete, ..Default::default()
                                };
                                for (node, failed) in [(a, fail_left), (b, fail_right)] {
                                    match (node, failed) {
                                        (PathNode::Return, false) => expected.happy_return = true,
                                        (PathNode::Return, true) => expected.return_after_failure = true,
                                        (PathNode::ErrorResponse, true) => expected.error_response = true,
                                        (PathNode::Propagate, true) if boundary == BoundaryKind::Closed =>
                                            expected.forbidden_escape = true,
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
