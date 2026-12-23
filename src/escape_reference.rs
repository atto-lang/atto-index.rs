//! Bounded reference may-escape propagation over an asserted complete typed graph.
//! This is not a compiler exporter, allocation decision, or proof of completeness.

use crate::Result;
use std::collections::VecDeque;

const MAX_NODES: usize = 65_536;
const MAX_EDGES: usize = 262_144;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllocationKind {
    Class,
    Struct,
    Closure,
    CaptureCell,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Boundary {
    Return = 1,
    LongerLivedStore = 2,
    Suspension = 4,
    ActorOrTask = 8,
    ForeignOrOpaque = 16,
    Unknown = 32,
    Deferred = 64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    CompleteGraph,
    PartialGraph,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Exposure {
    pub kind: AllocationKind,
    mask: u8,
}

impl Exposure {
    pub fn may_reach(&self, boundary: Boundary) -> bool {
        self.mask & boundary as u8 != 0
    }

    /// Candidate only: identity, ownership, destruction, pinning, alignment,
    /// suspension and target placement must be checked independently.
    pub fn local_candidate(&self) -> bool {
        self.mask == 0
    }
}

/// Each edge (owner, referent) means the owner may retain an alias to the
/// referent: fields, references, closure captures, or shared mutable cells.
/// By-value copies without retained references do not create such an edge.
/// Roots name boundary exposures, not proof of actual feasible execution.
/// Partial coverage conservatively adds Unknown to every allocation.
/// No recursion: cyclic object and closure graphs terminate.
pub fn analyze(
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
) -> Result<Vec<Exposure>> {
    if nodes.len() > MAX_NODES || edges.len() > MAX_EDGES || roots.len() > MAX_EDGES {
        return Err("escape graph exceeds reference limits".into());
    }
    // Validate every endpoint before allocating the adjacency inventory.
    if edges
        .iter()
        .any(|&(owner, referent)| owner >= nodes.len() || referent >= nodes.len())
    {
        return Err("escape edge has unknown allocation".into());
    }
    if roots.iter().any(|&(node, _)| node >= nodes.len()) {
        return Err("escape root has unknown allocation".into());
    }
    let mut successors = vec![Vec::new(); nodes.len()];
    for &(owner, referent) in edges {
        successors[owner].push(referent);
    }
    let initial = match coverage {
        Coverage::CompleteGraph => 0,
        Coverage::PartialGraph => Boundary::Unknown as u8,
    };
    let mut masks = vec![initial; nodes.len()];
    for &(node, boundary) in roots {
        masks[node] |= boundary as u8;
    }
    let mut queue = VecDeque::new();
    let mut queued = vec![false; nodes.len()];
    for (node, &mask) in masks.iter().enumerate() {
        if mask != 0 {
            queue.push_back(node);
            queued[node] = true;
        }
    }
    while let Some(owner) = queue.pop_front() {
        queued[owner] = false;
        for &referent in &successors[owner] {
            let next = masks[referent] | masks[owner];
            if next != masks[referent] {
                masks[referent] = next;
                if !queued[referent] {
                    queue.push_back(referent);
                    queued[referent] = true;
                }
            }
        }
    }
    Ok(nodes
        .iter()
        .copied()
        .zip(masks)
        .map(|(kind, mask)| Exposure { kind, mask })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [AllocationKind; 3] = [
        AllocationKind::Class,
        AllocationKind::Struct,
        AllocationKind::Closure,
    ];

    #[test]
    fn returned_closure_retains_nested_class_and_struct() {
        let result = analyze(
            &KINDS,
            &[(2, 0), (0, 1)],
            &[(2, Boundary::Return)],
            Coverage::CompleteGraph,
        )
        .unwrap();
        assert!(result.iter().all(|x| x.may_reach(Boundary::Return)));
        assert!(result.iter().all(|x| !x.local_candidate()));
    }

    #[test]
    fn escaping_capture_does_not_imply_reverse_escape() {
        let result = analyze(
            &KINDS,
            &[(2, 0)],
            &[(0, Boundary::LongerLivedStore)],
            Coverage::CompleteGraph,
        )
        .unwrap();
        assert!(result[0].may_reach(Boundary::LongerLivedStore));
        assert!(result[1].local_candidate());
        assert!(result[2].local_candidate());
    }

    #[test]
    fn independent_reasons_cycles_and_shared_capture_cells() {
        let nodes = [
            AllocationKind::Closure,
            AllocationKind::Closure,
            AllocationKind::CaptureCell,
            AllocationKind::Class,
        ];
        let result = analyze(
            &nodes,
            &[(0, 2), (1, 2), (2, 3), (3, 2)],
            &[(0, Boundary::Suspension), (1, Boundary::ForeignOrOpaque)],
            Coverage::CompleteGraph,
        )
        .unwrap();
        assert!(result[2].may_reach(Boundary::Suspension));
        assert!(result[2].may_reach(Boundary::ForeignOrOpaque));
        assert_eq!(result[2].mask, result[3].mask);
        assert!(!result[0].may_reach(Boundary::ForeignOrOpaque));
        assert!(!result[1].may_reach(Boundary::Suspension));
    }

    #[test]
    fn partial_graph_cannot_certify_any_local_candidate() {
        let result = analyze(
            &KINDS,
            &[],
            &[(2, Boundary::ActorOrTask)],
            Coverage::PartialGraph,
        )
        .unwrap();
        assert!(result.iter().all(|x| x.may_reach(Boundary::Unknown)));
        assert!(result.iter().all(|x| !x.local_candidate()));
        assert!(result[2].may_reach(Boundary::ActorOrTask));
    }

    #[test]
    fn malformed_inputs_fail_closed() {
        assert!(analyze(&KINDS, &[(0, 3)], &[], Coverage::CompleteGraph).is_err());
        assert!(analyze(&KINDS, &[(3, 0)], &[], Coverage::CompleteGraph).is_err());
        assert!(analyze(
            &KINDS,
            &[],
            &[(3, Boundary::Return)],
            Coverage::CompleteGraph
        )
        .is_err());
        assert!(analyze(
            &vec![AllocationKind::Class; MAX_NODES + 1],
            &[],
            &[],
            Coverage::CompleteGraph
        )
        .is_err());
        assert!(analyze(
            &KINDS,
            &vec![(0, 0); MAX_EDGES + 1],
            &[],
            Coverage::CompleteGraph
        )
        .is_err());
    }

    #[test]
    fn exhaustive_three_node_graphs_against_transitive_closure_oracle() {
        // All 512 directed graphs, including self-loops, and all eight
        // root sets. Repeat for each independently represented boundary.
        let boundaries = [
            Boundary::Return,
            Boundary::LongerLivedStore,
            Boundary::Suspension,
            Boundary::ActorOrTask,
            Boundary::ForeignOrOpaque,
            Boundary::Unknown,
            Boundary::Deferred,
        ];
        for graph in 0..512u16 {
            let mut edges = Vec::new();
            let mut reach = [[false; 3]; 3];
            for (i, row) in reach.iter_mut().enumerate() {
                for (j, cell) in row.iter_mut().enumerate() {
                    *cell = i == j || graph & (1 << (i * 3 + j)) != 0;
                    if graph & (1 << (i * 3 + j)) != 0 {
                        edges.push((i, j));
                    }
                }
            }
            for k in 0..3 {
                let via = reach[k];
                for row in &mut reach {
                    if row[k] {
                        for (cell, &path) in row.iter_mut().zip(&via) {
                            *cell |= path;
                        }
                    }
                }
            }
            for root_set in 0..8u8 {
                for boundary in boundaries {
                    let roots: Vec<_> = (0..3)
                        .filter(|&i| root_set & (1 << i) != 0)
                        .map(|i| (i, boundary))
                        .collect();
                    let actual = analyze(&KINDS, &edges, &roots, Coverage::CompleteGraph).unwrap();
                    for (j, exposure) in actual.iter().enumerate() {
                        let expected = roots.iter().any(|&(i, _)| reach[i][j]);
                        assert_eq!(exposure.may_reach(boundary), expected);
                        assert_eq!(exposure.local_candidate(), !expected);
                    }
                }
            }
        }
    }
    #[test]
    fn mixed_boundary_masks_and_partial_coverage_match_independent_oracle() {
        for graph in 0..512u16 {
            let edges: Vec<_> = (0..9)
                .filter(|&bit| graph & (1 << bit) != 0)
                .map(|bit| (bit / 3, bit % 3))
                .collect();
            // Independent reachability by enumerating paths of length 0..2.
            let reaches = |i: usize, j: usize| {
                i == j
                    || edges.contains(&(i, j))
                    || (0..3).any(|k| edges.contains(&(i, k)) && edges.contains(&(k, j)))
            };
            for a in 0..8u8 {
                for b in 0..8u8 {
                    let mut roots = Vec::new();
                    for i in 0..3 {
                        if a & (1 << i) != 0 {
                            roots.push((i, Boundary::Return));
                        }
                        if b & (1 << i) != 0 {
                            roots.push((i, Boundary::Deferred));
                        }
                    }
                    for coverage in [Coverage::CompleteGraph, Coverage::PartialGraph] {
                        let actual = analyze(&KINDS, &edges, &roots, coverage).unwrap();
                        for (j, value) in actual.iter().enumerate() {
                            let ret = (0..3).any(|i| a & (1 << i) != 0 && reaches(i, j));
                            let deferred = (0..3).any(|i| b & (1 << i) != 0 && reaches(i, j));
                            let unknown = coverage == Coverage::PartialGraph;
                            assert_eq!(value.may_reach(Boundary::Return), ret);
                            assert_eq!(value.may_reach(Boundary::Deferred), deferred);
                            assert_eq!(value.may_reach(Boundary::Unknown), unknown);
                            assert_eq!(value.local_candidate(), !(ret || deferred || unknown));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn root_budget_is_checked_before_propagation() {
        assert!(analyze(
            &KINDS,
            &[],
            &vec![(0, Boundary::Return); MAX_EDGES + 1],
            Coverage::CompleteGraph
        )
        .is_err());
    }

    #[test]
    fn maximal_inventory_preserves_all_boundaries_and_isolated_nodes() {
        let kinds = [
            AllocationKind::Class,
            AllocationKind::Struct,
            AllocationKind::Closure,
            AllocationKind::CaptureCell,
        ];
        let nodes: Vec<_> = (0..MAX_NODES).map(|i| kinds[i % 4]).collect();
        // All but the final allocation are retained transitively; that final
        // allocation must remain local under complete (but not partial) facts.
        let mut edges: Vec<_> = (0..MAX_NODES - 2).rev().map(|i| (i, i + 1)).collect();
        edges.push((MAX_NODES - 2, 0));
        edges.resize(MAX_EDGES, (0, 0));
        let boundaries = [
            Boundary::Return,
            Boundary::LongerLivedStore,
            Boundary::Suspension,
            Boundary::ActorOrTask,
            Boundary::ForeignOrOpaque,
            Boundary::Unknown,
            Boundary::Deferred,
        ];
        let mut roots: Vec<_> = boundaries.iter().copied().map(|b| (0, b)).collect();
        roots.resize(MAX_EDGES, (0, Boundary::Return));
        for coverage in [Coverage::CompleteGraph, Coverage::PartialGraph] {
            let exposures = analyze(&nodes, &edges, &roots, coverage).unwrap();
            assert_eq!(exposures.len(), MAX_NODES);
            for (i, e) in exposures.iter().enumerate() {
                assert_eq!(e.kind, nodes[i]);
                if i + 1 < MAX_NODES {
                    assert_eq!(e.mask, 127);
                    assert!(!e.local_candidate());
                } else {
                    assert_eq!(
                        e.mask,
                        if coverage == Coverage::PartialGraph {
                            32
                        } else {
                            0
                        }
                    );
                    assert_eq!(e.local_candidate(), coverage == Coverage::CompleteGraph);
                }
            }
        }
        edges[MAX_EDGES - 1] = (0, MAX_NODES);
        assert_eq!(
            analyze(&nodes, &edges, &roots, Coverage::CompleteGraph).unwrap_err(),
            "escape edge has unknown allocation"
        );
        edges[MAX_EDGES - 1] = (0, 0);
        roots[MAX_EDGES - 1] = (MAX_NODES, Boundary::Return);
        assert_eq!(
            analyze(&nodes, &edges, &roots, Coverage::CompleteGraph).unwrap_err(),
            "escape root has unknown allocation"
        );
        println!("ESCAPE_MAXIMUM_INVENTORY_PASS nodes=65536 edges=262144 roots=262144 boundaries=7 complete_partial=2 malformed=2");
    }
}
