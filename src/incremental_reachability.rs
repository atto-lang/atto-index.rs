//! Host-only bounded reachability reference for exact edge-delta maintenance.
//! Additions propagate through the current closure; removals rebuild the
//! bounded closure. This is a differential reference, not a production
//! differential-dataflow engine or a linked-package impact query.
use crate::Result;
use std::collections::{BTreeSet, VecDeque};

pub const MAX_NODES: usize = 256;
pub const MAX_EDGES: usize = 4096;
pub const MAX_PAIRS: usize = MAX_NODES * MAX_NODES;

pub type Edge = (u16, u16);
pub type Pair = (u16, u16);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EdgeChange {
    Add(Edge),
    Remove(Edge),
}

/// Exact symmetric difference of the reachability relation across one batch.
/// Pairs are non-reflexive unless a nonempty cycle reaches the node itself.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClosureDelta {
    pub added: BTreeSet<Pair>,
    pub removed: BTreeSet<Pair>,
}

impl ClosureDelta {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reachability {
    nodes: usize,
    edges: BTreeSet<Edge>,
    closure: BTreeSet<Pair>,
}

fn adjacency(nodes: usize, edges: &BTreeSet<Edge>) -> Vec<Vec<u16>> {
    let mut out = vec![Vec::new(); nodes];
    for &(from, to) in edges {
        out[from as usize].push(to);
    }
    out
}

fn closure_of(nodes: usize, edges: &BTreeSet<Edge>) -> BTreeSet<Pair> {
    let adjacency = adjacency(nodes, edges);
    let mut out = BTreeSet::new();
    for start in 0..nodes {
        let mut seen = vec![false; nodes];
        let mut queue: VecDeque<u16> = adjacency[start].iter().copied().collect();
        for &next in &adjacency[start] {
            seen[next as usize] = true;
        }
        while let Some(node) = queue.pop_front() {
            for &next in &adjacency[node as usize] {
                if !seen[next as usize] {
                    seen[next as usize] = true;
                    queue.push_back(next);
                }
            }
        }
        for (target, &reached) in seen.iter().enumerate() {
            if reached {
                out.insert((start as u16, target as u16));
            }
        }
    }
    out
}

/// Add one fresh edge to a valid closure without rescanning the graph.
/// `predecessors(u) x successors(v)` is exactly the new reachability induced
/// by this edge; existing pairs are reinserted harmlessly.
fn propagate_add(closure: &mut BTreeSet<Pair>, nodes: usize, from: u16, to: u16) {
    let predecessors: Vec<u16> = (0..nodes as u16)
        .filter(|&node| node == from || closure.contains(&(node, from)))
        .collect();
    let successors: Vec<u16> = (0..nodes as u16)
        .filter(|&node| node == to || closure.contains(&(to, node)))
        .collect();
    for &source in &predecessors {
        for &target in &successors {
            closure.insert((source, target));
        }
    }
}

fn checked_edge(nodes: usize, edge: Edge) -> Result<()> {
    if edge.0 as usize >= nodes || edge.1 as usize >= nodes {
        return Err("reachability edge endpoint outside bounded node set".into());
    }
    Ok(())
}

impl Reachability {
    pub fn new(nodes: usize, edges: impl IntoIterator<Item = Edge>) -> Result<Self> {
        if nodes == 0 || nodes > MAX_NODES {
            return Err("reachability node budget".into());
        }
        let edges: BTreeSet<Edge> = edges.into_iter().collect();
        if edges.len() > MAX_EDGES {
            return Err("reachability edge budget".into());
        }
        for &edge in &edges {
            checked_edge(nodes, edge)?;
        }
        let closure = closure_of(nodes, &edges);
        Ok(Self {
            nodes,
            edges,
            closure,
        })
    }

    pub fn nodes(&self) -> usize {
        self.nodes
    }

    pub fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        self.edges.iter().copied()
    }

    /// Non-reflexive reachability, except that a nonempty cycle makes a node
    /// reach itself. This table is exact for the supplied edge set.
    pub fn closure(&self) -> impl Iterator<Item = Pair> + '_ {
        self.closure.iter().copied()
    }

    pub fn reaches(&self, from: u16, to: u16) -> bool {
        self.closure.contains(&(from, to))
    }

    pub fn pair_count(&self) -> usize {
        self.closure.len()
    }

    /// Apply one validated batch atomically and return the exact closure delta.
    /// Duplicate or contradictory batch entries are rejected before mutation.
    /// Add-only batches use closure propagation; any removal rebuilds the
    /// bounded closure and is therefore not an incremental deletion algorithm.
    pub fn apply(&mut self, changes: &[EdgeChange]) -> Result<ClosureDelta> {
        if changes.is_empty() {
            return Ok(ClosureDelta::default());
        }
        let mut seen = BTreeSet::new();
        let mut next_edges = self.edges.clone();
        let mut adds = Vec::new();
        for change in changes {
            let (edge, add) = match *change {
                EdgeChange::Add(edge) => (edge, true),
                EdgeChange::Remove(edge) => (edge, false),
            };
            checked_edge(self.nodes, edge)?;
            if !seen.insert(edge) {
                return Err("duplicate reachability edge in delta batch".into());
            }
            if add {
                if next_edges.insert(edge) {
                    adds.push(edge);
                }
            } else {
                next_edges.remove(&edge);
            }
        }
        if next_edges.len() > MAX_EDGES {
            return Err("reachability edge budget".into());
        }

        let previous = self.closure.clone();
        let next_closure = if changes
            .iter()
            .all(|change| matches!(change, EdgeChange::Add(_)))
        {
            let mut closure = previous.clone();
            adds.sort_unstable();
            for (from, to) in adds {
                propagate_add(&mut closure, self.nodes, from, to);
            }
            closure
        } else {
            closure_of(self.nodes, &next_edges)
        };

        self.edges = next_edges;
        self.closure = next_closure;
        Ok(ClosureDelta {
            added: self.closure.difference(&previous).copied().collect(),
            removed: previous.difference(&self.closure).copied().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pairs: &[Pair]) -> BTreeSet<Pair> {
        pairs.iter().copied().collect()
    }

    fn members(graph: &Reachability) -> BTreeSet<Pair> {
        graph.closure().collect()
    }

    #[test]
    fn chain_cycle_and_self_reachability() {
        let mut graph = Reachability::new(4, [(0, 1), (1, 2)]).unwrap();
        assert_eq!(members(&graph), set(&[(0, 1), (0, 2), (1, 2)]));
        let delta = graph.apply(&[EdgeChange::Add((2, 0))]).unwrap();
        assert_eq!(
            delta.added,
            set(&[(0, 0), (1, 0), (1, 1), (2, 0), (2, 1), (2, 2)])
        );
        assert!(delta.removed.is_empty());
        assert!(graph.reaches(0, 0));
        assert!(!graph.reaches(3, 3));
    }

    #[test]
    fn removing_a_bridge_returns_exactly_the_lost_pairs() {
        let mut graph = Reachability::new(4, [(0, 1), (1, 2), (2, 3)]).unwrap();
        assert_eq!(graph.pair_count(), 6);
        let delta = graph.apply(&[EdgeChange::Remove((1, 2))]).unwrap();
        assert_eq!(delta.removed, set(&[(0, 2), (0, 3), (1, 2), (1, 3)]));
        assert!(delta.added.is_empty());
        assert_eq!(members(&graph), set(&[(0, 1), (2, 3)]));
    }

    #[test]
    fn atomic_batches_reject_duplicates_and_bad_endpoints() {
        let mut graph = Reachability::new(3, [(0, 1)]).unwrap();
        let before = graph.clone();
        assert!(graph
            .apply(&[EdgeChange::Add((1, 2)), EdgeChange::Remove((1, 2))])
            .is_err());
        assert_eq!(graph, before);
        assert!(graph.apply(&[EdgeChange::Add((0, 3))]).is_err());
        assert_eq!(graph, before);
        assert!(Reachability::new(0, std::iter::empty()).is_err());
        assert!(Reachability::new(MAX_NODES + 1, std::iter::empty()).is_err());
    }

    #[test]
    fn no_op_changes_have_no_delta() {
        let mut graph = Reachability::new(3, [(0, 1), (1, 2)]).unwrap();
        assert!(graph.apply(&[EdgeChange::Add((0, 1))]).unwrap().is_empty());
        assert!(graph
            .apply(&[EdgeChange::Remove((2, 0))])
            .unwrap()
            .is_empty());
        assert_eq!(graph.pair_count(), 3);
    }

    #[test]
    fn randomized_batches_match_full_recomputation() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let nodes = 9usize;
        let mut graph = Reachability::new(nodes, std::iter::empty()).unwrap();
        for round in 0..400 {
            let mut changes = Vec::new();
            let count = 1 + (random() as usize % 6);
            let mut seen = BTreeSet::new();
            while changes.len() < count {
                let from = (random() as usize % nodes) as u16;
                let to = (random() as usize % nodes) as u16;
                if !seen.insert((from, to)) {
                    continue;
                }
                changes.push(if random() & 1 == 0 {
                    EdgeChange::Add((from, to))
                } else {
                    EdgeChange::Remove((from, to))
                });
            }
            let previous = members(&graph);
            let delta = graph.apply(&changes).unwrap();
            let mut expected_edges: BTreeSet<Edge> = graph.edges().collect();
            for change in &changes {
                match *change {
                    EdgeChange::Add(edge) => {
                        expected_edges.insert(edge);
                    }
                    EdgeChange::Remove(edge) => {
                        expected_edges.remove(&edge);
                    }
                }
            }
            let expected = closure_of(nodes, &expected_edges);
            assert_eq!(members(&graph), expected, "round {round}");
            assert_eq!(
                delta.added,
                expected
                    .difference(&previous)
                    .copied()
                    .collect::<BTreeSet<_>>(),
                "added delta round {round}"
            );
            assert_eq!(
                delta.removed,
                previous
                    .difference(&expected)
                    .copied()
                    .collect::<BTreeSet<_>>(),
                "removed delta round {round}"
            );
            for (from, _) in expected_edges {
                for to in 0..nodes as u16 {
                    assert_eq!(graph.reaches(from, to), expected.contains(&(from, to)));
                }
            }
        }
    }

    #[test]
    fn edge_and_pair_budgets_fail_closed() {
        let full: Vec<Edge> = (0..MAX_NODES as u16)
            .flat_map(|from| (0..MAX_NODES as u16).map(move |to| (from, to)))
            .take(MAX_EDGES + 1)
            .collect();
        assert!(Reachability::new(MAX_NODES, full).is_err());
        let mut graph = Reachability::new(MAX_NODES, std::iter::empty()).unwrap();
        let overflow = (0..=MAX_EDGES as u16)
            .map(|i| EdgeChange::Add((i % MAX_NODES as u16, i / MAX_NODES as u16)))
            .collect::<Vec<_>>();
        assert!(graph.apply(&overflow).is_err());
        assert_eq!(graph.pair_count(), 0);
        assert!(graph.pair_count() <= MAX_PAIRS);
    }
}
