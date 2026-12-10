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
