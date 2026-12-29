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

/// Seven boundary ranks per node in enum-bit order; None means absent.
/// A seed must have rank zero; every nonseed present bit must have a strictly
/// smaller ranked predecessor. Ranks are bounded by the node count.
/// This certificate checks exact least-fixed-point graph exposure only, never
/// producer completeness, executable feasibility or placement safety.
pub type EscapeRanks = [Option<u32>; 7];

pub fn verify_exposure_certificate(
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
    ranks: &[EscapeRanks],
) -> Result<Vec<Exposure>> {
    let n = nodes.len();
    if n > MAX_NODES || edges.len() > MAX_EDGES || roots.len() > MAX_EDGES
        || ranks.len() != n
    {
        return Err("escape certificate inventory exceeds limits or mismatches nodes".into());
    }
    if edges.iter().any(|&(a, b)| a >= n || b >= n)
        || roots.iter().any(|&(a, _)| a >= n)
    {
        return Err("escape certificate endpoint out of bounds".into());
    }
    let initial = if coverage == Coverage::PartialGraph {
        Boundary::Unknown as u8
    } else {
        0
    };
    let mut seeds = vec![initial; n];
    for &(node, boundary) in roots {
        seeds[node] |= boundary as u8;
    }
    let mut masks = vec![0_u8; n];
    let mut witnessed = vec![0_u8; n];
    for (i, row) in ranks.iter().enumerate() {
        for (bit, rank) in row.iter().enumerate() {
            let flag = 1_u8 << bit;
            let seed = seeds[i] & flag != 0;
            match rank {
                None if !seed => {}
                Some(0) if seed => {
                    masks[i] |= flag;
                    witnessed[i] |= flag;
                }
                Some(r) if !seed && *r > 0 && (*r as usize) < n => {
                    masks[i] |= flag;
                }
                _ => return Err("escape certificate invalid seed or rank".into()),
            }
        }
    }
    for &(a, b) in edges {
        if masks[a] & !masks[b] != 0 {
            return Err("escape certificate not closed under retention".into());
        }
        for bit in 0..7 {
            if let (Some(from), Some(to)) = (ranks[a][bit], ranks[b][bit]) {
                if from < to {
                    witnessed[b] |= 1_u8 << bit;
                }
            }
        }
    }
    if masks != witnessed {
        return Err("escape certificate lacks ranked predecessor".into());
    }
    Ok(nodes.iter().copied().zip(masks)
        .map(|(kind, mask)| Exposure { kind, mask }).collect())
}

#[cfg(test)]
mod certificate_tests {
    use super::*;

    #[test]
    fn certificate_checks_all_three_node_single_boundary_rank_assignments() {
        let nodes = [AllocationKind::Class, AllocationKind::Struct, AllocationKind::Closure];
        let mut accepted = 0;
        let mut rejected = 0;
        for graph in 0..512_u16 {
            let edges: Vec<_> = (0..9)
                .filter(|&bit| graph & (1 << bit) != 0)
                .map(|bit| (bit / 3, bit % 3)).collect();
            for seed in 0..8_u8 {
                let roots: Vec<_> = (0..3)
                    .filter(|&i| seed & (1 << i) != 0)
                    .map(|i| (i, Boundary::Return)).collect();
                let expected = analyze(&nodes, &edges, &roots, Coverage::CompleteGraph).unwrap();
                let mut witnesses = 0;
                for assignment in 0..64_u32 {
                    let mut ranks = [[None; 7]; 3];
                    for (i, row) in ranks.iter_mut().enumerate() {
                        let r = (assignment >> (2 * i)) & 3;
                        if r != 3 {
                            row[0] = Some(r);
                        }
                    }
                    match verify_exposure_certificate(&nodes, &edges, &roots,
                        Coverage::CompleteGraph, &ranks) {
                        Ok(actual) => {
                            assert_eq!(actual, expected);
                            accepted += 1;
                            witnesses += 1;
                        }
                        Err(_) => rejected += 1,
                    }
                }
                assert!(witnesses > 0);
            }
        }
        assert_eq!((accepted, rejected), (6_784, 255_360));
    }

    #[test]
    fn mixed_bits_partial_and_cycles_fail_closed() {
        let nodes = [AllocationKind::Closure, AllocationKind::CaptureCell, AllocationKind::Class];
        let edges = [(0, 1), (1, 2), (2, 1)];
        let roots = [(0, Boundary::Deferred), (2, Boundary::Return)];
        let mut ranks = [[None; 7]; 3];
        for (i, row) in ranks.iter_mut().enumerate() {
            row[5] = Some(0);
            row[6] = Some(i as u32);
        }
        ranks[2][0] = Some(0);
        ranks[1][0] = Some(1);
        let actual = verify_exposure_certificate(&nodes, &edges, &roots,
            Coverage::PartialGraph, &ranks).unwrap();
        assert_eq!(actual, analyze(&nodes, &edges, &roots, Coverage::PartialGraph).unwrap());
        let mut missing_unknown = ranks;
        missing_unknown[0][5] = None;
        assert!(verify_exposure_certificate(&nodes, &edges, &roots,
            Coverage::PartialGraph, &missing_unknown).is_err());
        let mut invented_cycle = ranks;
        invented_cycle[1][2] = Some(1);
        invented_cycle[2][2] = Some(1);
        assert!(verify_exposure_certificate(&nodes, &edges, &roots,
            Coverage::PartialGraph, &invented_cycle).is_err());
        assert!(verify_exposure_certificate(&nodes, &[(0, 3)], &roots,
            Coverage::PartialGraph, &ranks).is_err());
        assert!(verify_exposure_certificate(&nodes, &edges, &roots,
            Coverage::PartialGraph, &ranks[..2]).is_err());
    }
}

/// Construct shortest-path ranks for all seven independent boundaries.
/// The certificate checker is intentionally separate from this producer.
/// Partial coverage adds Unknown roots at every node.
pub fn generate_exposure_certificate(
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
) -> Result<Vec<EscapeRanks>> {
    let n = nodes.len();
    if n > MAX_NODES || edges.len() > MAX_EDGES || roots.len() > MAX_EDGES {
        return Err("escape certificate inventory exceeds limits".into());
    }
    if edges.iter().any(|&(a, b)| a >= n || b >= n)
        || roots.iter().any(|&(a, _)| a >= n)
    {
        return Err("escape certificate endpoint out of bounds".into());
    }
    let mut successors = vec![Vec::new(); n];
    for &(a, b) in edges {
        successors[a].push(b);
    }
    let mut ranks: Vec<EscapeRanks> = vec![[None; 7]; n];
    if coverage == Coverage::PartialGraph {
        for row in &mut ranks {
            row[5] = Some(0);
        }
    }
    for &(node, boundary) in roots {
        let bit = (boundary as u8).trailing_zeros() as usize;
        ranks[node][bit] = Some(0);
    }
    for bit in 0..7 {
        let mut queue: VecDeque<usize> = ranks
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row[bit].is_some().then_some(i))
            .collect();
        while let Some(a) = queue.pop_front() {
            let next = ranks[a][bit].ok_or("missing queued rank")? + 1;
            for &b in &successors[a] {
                if ranks[b][bit].is_none() {
                    if next as usize >= n {
                        return Err("escape certificate rank exceeds graph".into());
                    }
                    ranks[b][bit] = Some(next);
                    queue.push_back(b);
                }
            }
        }
    }
    Ok(ranks)
}

#[cfg(test)]
mod generator_tests {
    use super::*;

    #[test]
    fn exhaustive_generator_replays_independent_oracle() {
        let nodes = [
            AllocationKind::Class,
            AllocationKind::Struct,
            AllocationKind::Closure,
        ];
        for graph in 0..512_u16 {
            let edges: Vec<_> = (0..9)
                .filter(|&bit| graph & (1 << bit) != 0)
                .map(|bit| (bit / 3, bit % 3))
                .collect();
            for a in 0..8_u8 {
                for b in 0..8_u8 {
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
                        let ranks = generate_exposure_certificate(&nodes, &edges, &roots, coverage)
                            .unwrap();
                        let actual = verify_exposure_certificate(
                            &nodes, &edges, &roots, coverage, &ranks
                        ).unwrap();
                        assert_eq!(actual, analyze(&nodes, &edges, &roots, coverage).unwrap());
                        for (j, row) in ranks.iter().enumerate() {
                            for (mask, bit) in [(a, 0), (b, 6)] {
                                let seeds = (0..3).filter(|i| mask & (1 << i) != 0);
                                let expected = if mask & (1 << j) != 0 {
                                    Some(0)
                                } else if seeds.clone().any(|i| edges.contains(&(i, j))) {
                                    Some(1)
                                } else if seeds.clone().any(|i| {
                                    (0..3).any(|k| edges.contains(&(i,k)) && edges.contains(&(k,j)))
                                }) {
                                    Some(2)
                                } else {
                                    None
                                };
                                assert_eq!(row[bit], expected);
                            }
                            assert_eq!(row[5], if coverage == Coverage::PartialGraph {
                                Some(0)
                            } else {
                                None
                            });
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn maximum_chain_and_all_boundary_bits() {
        let nodes = vec![AllocationKind::CaptureCell; MAX_NODES];
        let edges: Vec<_> = (0..MAX_NODES - 1).rev().map(|i| (i, i+1)).collect();
        let boundaries = [
            Boundary::Return, Boundary::LongerLivedStore, Boundary::Suspension,
            Boundary::ActorOrTask, Boundary::ForeignOrOpaque, Boundary::Unknown,
            Boundary::Deferred,
        ];
        let roots: Vec<_> = boundaries.into_iter().map(|b| (0,b)).collect();
        let ranks = generate_exposure_certificate(&nodes, &edges, &roots,
            Coverage::CompleteGraph).unwrap();
        assert_eq!(ranks[MAX_NODES - 1], [Some((MAX_NODES - 1) as u32); 7]);
        let exposures = verify_exposure_certificate(&nodes, &edges, &roots,
            Coverage::CompleteGraph, &ranks).unwrap();
        assert!(exposures.iter().all(|e| e.mask == 127));
        assert!(generate_exposure_certificate(&nodes, &[(0,MAX_NODES)], &roots,
            Coverage::CompleteGraph).is_err());
        assert!(generate_exposure_certificate(&[], &[], &roots,
            Coverage::CompleteGraph).is_err());
        assert!(generate_exposure_certificate(&[], &[], &[],
            Coverage::PartialGraph).unwrap().is_empty());
    }
}

/// Independently check that ranks are not merely valid reachability witnesses,
/// but exact shortest retention distances. On every retained edge, distance
/// can increase by at most one. The base verifier checks seed and path soundness.
pub fn verify_shortest_exposure_certificate(
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
    ranks: &[EscapeRanks],
) -> Result<Vec<Exposure>> {
    let result = verify_exposure_certificate(nodes, edges, roots, coverage, ranks)?;
    for &(a, b) in edges {
        for bit in 0..7 {
            if let (Some(from), Some(to)) = (ranks[a][bit], ranks[b][bit]) {
                if to > from + 1 {
                    return Err("escape certificate rank is not shortest".into());
                }
            }
        }
    }
    Ok(result)
}

/// A path is an explanation of a may-exposure, not of a feasible execution.
/// PartialGraph never authorizes a negative conclusion about the source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EscapeExplanation {
    RetentionPath(Vec<usize>),
    PartialCoverage,
    NoKnownPath { partial: bool },
}

/// Check the full certificate before returning any explanation. Choose the
/// smallest predecessor node index at each shortest-distance step, making the
/// result independent of edge/root ordering and duplicate edges. Node indices
/// are local to this graph; callers must bind them to a verified snapshot.
pub fn explain_exposure(
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
    ranks: &[EscapeRanks],
    target: usize,
    boundary: Boundary,
) -> Result<EscapeExplanation> {
    if target >= nodes.len() {
        return Err("escape explanation target out of bounds".into());
    }
    verify_shortest_exposure_certificate(nodes, edges, roots, coverage, ranks)?;
    let partial = coverage == Coverage::PartialGraph;
    if partial && boundary == Boundary::Unknown {
        return Ok(EscapeExplanation::PartialCoverage);
    }
    let bit = (boundary as u8).trailing_zeros() as usize;
    let Some(distance) = ranks[target][bit] else {
        return Ok(EscapeExplanation::NoKnownPath { partial });
    };
    let mut parents = vec![None::<usize>; nodes.len()];
    for &(a, b) in edges {
        if let (Some(from), Some(to)) = (ranks[a][bit], ranks[b][bit]) {
            if from + 1 == to && parents[b].map_or(true, |old| a < old) {
                parents[b] = Some(a);
            }
        }
    }
    let mut path = Vec::with_capacity(distance as usize + 1);
    let mut current = target;
    path.push(current);
    for _ in 0..distance {
        current = parents[current].ok_or("missing shortest retention predecessor")?;
        path.push(current);
    }
    path.reverse();
    Ok(EscapeExplanation::RetentionPath(path))
}

#[cfg(test)]
mod explanation_tests {
    use super::*;

    #[test]
    fn valid_but_nonshortest_rank_rejected_by_stricter_checker() {
        let nodes = [AllocationKind::Class, AllocationKind::Struct, AllocationKind::Closure];
        let edges = [(0, 1), (1, 2), (0, 2)];
        let roots = [(0, Boundary::Return)];
        let mut ranks = [[None; 7]; 3];
        for (i, row) in ranks.iter_mut().enumerate() {
            row[0] = Some(i as u32);
        }
        assert!(verify_exposure_certificate(&nodes, &edges, &roots,
            Coverage::CompleteGraph, &ranks).is_ok());
        assert!(verify_shortest_exposure_certificate(&nodes, &edges, &roots,
            Coverage::CompleteGraph, &ranks).is_err());
        let shortest = generate_exposure_certificate(&nodes, &edges, &roots,
            Coverage::CompleteGraph).unwrap();
        assert_eq!(explain_exposure(&nodes, &edges, &roots, Coverage::CompleteGraph,
            &shortest, 2, Boundary::Return).unwrap(),
            EscapeExplanation::RetentionPath(vec![0, 2]));
    }

    #[test]
    fn deterministic_paths_and_partial_coverage() {
        let nodes = [AllocationKind::Closure, AllocationKind::Struct,
            AllocationKind::CaptureCell, AllocationKind::Class];
        let edges = [(0, 2), (0, 1), (2, 3), (1, 3), (3, 0), (1, 3)];
        let roots = [(0, Boundary::Deferred)];
        let ranks = generate_exposure_certificate(&nodes, &edges, &roots,
            Coverage::PartialGraph).unwrap();
        let reversed: Vec<_> = edges.iter().rev().copied().collect();
        for es in [&edges[..], &reversed[..]] {
            assert_eq!(explain_exposure(&nodes, es, &roots, Coverage::PartialGraph,
                &ranks, 3, Boundary::Deferred).unwrap(),
                EscapeExplanation::RetentionPath(vec![0, 1, 3]));
            assert_eq!(explain_exposure(&nodes, es, &roots, Coverage::PartialGraph,
                &ranks, 3, Boundary::Unknown).unwrap(), EscapeExplanation::PartialCoverage);
            assert_eq!(explain_exposure(&nodes, es, &roots, Coverage::PartialGraph,
                &ranks, 3, Boundary::Return).unwrap(),
                EscapeExplanation::NoKnownPath { partial: true });
        }
        assert!(explain_exposure(&nodes, &edges, &roots, Coverage::PartialGraph,
            &ranks, 4, Boundary::Return).is_err());
    }
}

/// Digests supplied by an independently verified snapshot loader. These are
/// identity bindings, not authentication or producer-completeness evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EscapeSnapshotIdentity {
    pub source_manifest: [u8; 32],
    pub producer_identity: [u8; 32],
    pub analysis_scope: [u8; 32],
}

/// Canonical graph identity, including stable node IDs in ordinal order.
/// Edge/root order and exact duplicates are nonsemantic. Node order is not:
/// rank rows and explanations refer to local ordinals. The caller must obtain
/// the snapshot identity and node IDs from a trusted checked-fact inventory.
pub fn escape_graph_digest(
    snapshot: EscapeSnapshotIdentity,
    stable_ids: &[[u8; 32]],
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
) -> Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeSet;
    let n = nodes.len();
    if n > MAX_NODES || edges.len() > MAX_EDGES || roots.len() > MAX_EDGES
        || stable_ids.len() != n
    {
        return Err("escape binding inventory exceeds limits or mismatches nodes".into());
    }
    if edges.iter().any(|&(a, b)| a >= n || b >= n)
        || roots.iter().any(|&(a, _)| a >= n)
    {
        return Err("escape binding endpoint out of bounds".into());
    }
    if stable_ids.iter().collect::<BTreeSet<_>>().len() != n {
        return Err("duplicate stable escape node identity".into());
    }
    let canonical_edges: BTreeSet<_> = edges.iter().copied().collect();
    let canonical_roots: BTreeSet<_> = roots.iter()
        .map(|&(node, boundary)| (node, boundary as u8)).collect();
    let mut hash = Sha256::new();
    hash.update(b"atto-escape-graph-binding-v1\0");
    hash.update(snapshot.source_manifest);
    hash.update(snapshot.producer_identity);
    hash.update(snapshot.analysis_scope);
    hash.update([match coverage {
        Coverage::CompleteGraph => 0,
        Coverage::PartialGraph => 1,
    }]);
    hash.update((n as u32).to_be_bytes());
    for (id, kind) in stable_ids.iter().zip(nodes) {
        hash.update(id);
        hash.update([match kind {
            AllocationKind::Class => 1,
            AllocationKind::Struct => 2,
            AllocationKind::Closure => 3,
            AllocationKind::CaptureCell => 4,
        }]);
    }
    hash.update((canonical_edges.len() as u32).to_be_bytes());
    for (a, b) in canonical_edges {
        hash.update((a as u32).to_be_bytes());
        hash.update((b as u32).to_be_bytes());
    }
    hash.update((canonical_roots.len() as u32).to_be_bytes());
    for (node, boundary) in canonical_roots {
        hash.update((node as u32).to_be_bytes());
        hash.update([boundary]);
    }
    Ok(hash.finalize().into())
}

/// Reject stale graph/snapshot bindings before accepting rank claims.
/// The expected digest is from the certificate, but snapshot and graph inputs
/// must come from the caller's independently verified current inventory.
#[allow(clippy::too_many_arguments)]
pub fn verify_bound_exposure_certificate(
    snapshot: EscapeSnapshotIdentity,
    stable_ids: &[[u8; 32]],
    nodes: &[AllocationKind],
    edges: &[(usize, usize)],
    roots: &[(usize, Boundary)],
    coverage: Coverage,
    expected_digest: [u8; 32],
    ranks: &[EscapeRanks],
) -> Result<Vec<Exposure>> {
    if escape_graph_digest(snapshot, stable_ids, nodes, edges, roots, coverage)?
        != expected_digest
    {
        return Err("escape certificate graph binding mismatch".into());
    }
    verify_shortest_exposure_certificate(nodes, edges, roots, coverage, ranks)
}

#[cfg(test)]
mod binding_tests {
    use super::*;

    #[test]
    fn binding_rejects_stale_snapshot_and_structural_changes() {
        let identity = EscapeSnapshotIdentity {
            source_manifest: [1; 32],
            producer_identity: [2; 32],
            analysis_scope: [3; 32],
        };
        let ids = [[4; 32], [5; 32], [6; 32]];
        let nodes = [AllocationKind::Closure, AllocationKind::Struct, AllocationKind::Class];
        let edges = [(0, 1), (1, 2)];
        let roots = [(0, Boundary::Return)];
        let coverage = Coverage::CompleteGraph;
        let digest = escape_graph_digest(identity, &ids, &nodes, &edges, &roots, coverage).unwrap();
        let ranks = generate_exposure_certificate(&nodes, &edges, &roots, coverage).unwrap();
        assert!(verify_bound_exposure_certificate(identity, &ids, &nodes, &edges, &roots,
            coverage, digest, &ranks).is_ok());
        let permuted = [(1, 2), (0, 1), (0, 1)];
        let duplicate_roots = [(0, Boundary::Return), (0, Boundary::Return)];
        assert_eq!(digest, escape_graph_digest(identity, &ids, &nodes, &permuted,
            &duplicate_roots, coverage).unwrap());
        let changed = [
            EscapeSnapshotIdentity { source_manifest: [7; 32], ..identity },
            EscapeSnapshotIdentity { producer_identity: [7; 32], ..identity },
            EscapeSnapshotIdentity { analysis_scope: [7; 32], ..identity },
        ];
        for stale in changed {
            assert!(verify_bound_exposure_certificate(stale, &ids, &nodes, &edges,
                &roots, coverage, digest, &ranks).is_err());
        }
        let reordered = [ids[1], ids[0], ids[2]];
        let changed_kinds = [AllocationKind::Struct, nodes[1], nodes[2]];
        for other in [
            escape_graph_digest(identity, &reordered, &nodes, &edges, &roots, coverage),
            escape_graph_digest(identity, &ids, &changed_kinds, &edges, &roots, coverage),
            escape_graph_digest(identity, &ids, &nodes, &[(0, 1)], &roots, coverage),
            escape_graph_digest(identity, &ids, &nodes, &edges, &[(0, Boundary::Deferred)], coverage),
            escape_graph_digest(identity, &ids, &nodes, &edges, &roots, Coverage::PartialGraph),
        ] {
            assert_ne!(digest, other.unwrap());
        }
        assert!(escape_graph_digest(identity, &[ids[0]; 3], &nodes, &edges, &roots, coverage).is_err());
        assert!(escape_graph_digest(identity, &ids[..2], &nodes, &edges, &roots, coverage).is_err());
        assert!(escape_graph_digest(identity, &ids, &nodes, &[(0, 3)], &roots, coverage).is_err());
    }
}

/// Incremental reference for an unchanged, ordered allocation inventory.
/// Old ranks are checked before reuse. A changed node identity/kind, producer,
/// dependency or analysis scope must instead trigger a clean rebuild at the
/// caller. No database publication, authenticated provenance or placement
/// decision is implied. Edge and root duplicates are semantically irrelevant.
#[allow(clippy::too_many_arguments)]
pub fn update_exposure_reference(
    nodes: &[AllocationKind],
    old_edges: &[(usize, usize)],
    old_roots: &[(usize, Boundary)],
    old_coverage: Coverage,
    old_ranks: &[EscapeRanks],
    new_edges: &[(usize, usize)],
    new_roots: &[(usize, Boundary)],
    new_coverage: Coverage,
) -> Result<Vec<Exposure>> {
    use std::collections::BTreeSet;
    let n = nodes.len();
    let old = verify_shortest_exposure_certificate(
        nodes, old_edges, old_roots, old_coverage, old_ranks,
    )?;
    if new_edges.len() > MAX_EDGES || new_roots.len() > MAX_EDGES
        || new_edges.iter().any(|&(a, b)| a >= n || b >= n)
        || new_roots.iter().any(|&(i, _)| i >= n)
    {
        return Err("incremental escape graph invalid".into());
    }

    let before: BTreeSet<_> = old_edges.iter().copied().collect();
    let after: BTreeSet<_> = new_edges.iter().copied().collect();
    let before_roots: BTreeSet<_> = old_roots.iter().map(|&(i, b)| (i, b as u8)).collect();
    let after_roots: BTreeSet<_> = new_roots.iter().map(|&(i, b)| (i, b as u8)).collect();

    // Invalidation follows the union so removals through cycles cannot retain
    // self-supporting stale bits. Seed all nodes for a coverage transition.
    let mut union = vec![Vec::new(); n];
    let mut successors = vec![Vec::new(); n];
    for &(a, b) in before.union(&after) {
        union[a].push(b);
    }
    for &(a, b) in &after {
        successors[a].push(b);
    }
    let mut dirty = vec![old_coverage != new_coverage; n];
    for &(_, b) in before.symmetric_difference(&after) {
        dirty[b] = true;
    }
    for &(i, _) in before_roots.symmetric_difference(&after_roots) {
        dirty[i] = true;
    }
    let mut queue: VecDeque<_> = dirty.iter().enumerate()
        .filter_map(|(i, &d)| d.then_some(i)).collect();
    while let Some(i) = queue.pop_front() {
        for &j in &union[i] {
            if !dirty[j] {
                dirty[j] = true;
                queue.push_back(j);
            }
        }
    }

    // Reset the affected subgraph, retaining only verified unaffected facts.
    // External incoming edges seed it; no edge leaves it for a clean node.
    let unknown = if new_coverage == Coverage::PartialGraph {
        Boundary::Unknown as u8
    } else {
        0
    };
    let mut masks: Vec<_> = old.iter().enumerate()
        .map(|(i, e)| if dirty[i] { unknown } else { e.mask }).collect();
    for &(i, b) in new_roots {
        if dirty[i] {
            masks[i] |= b as u8;
        }
    }
    for &(a, b) in &after {
        if !dirty[a] && dirty[b] {
            let incoming = masks[a];
            masks[b] |= incoming;
        }
    }
    let mut queued = vec![false; n];
    for i in 0..n {
        if dirty[i] && masks[i] != 0 {
            queue.push_back(i);
            queued[i] = true;
        }
    }
    while let Some(i) = queue.pop_front() {
        queued[i] = false;
        for &j in &successors[i] {
            if !dirty[j] {
                return Err("incremental invalidation not closed".into());
            }
            let next = masks[j] | masks[i];
            if next != masks[j] {
                masks[j] = next;
                if !queued[j] {
                    queue.push_back(j);
                    queued[j] = true;
                }
            }
        }
    }
    Ok(nodes.iter().copied().zip(masks)
        .map(|(kind, mask)| Exposure { kind, mask }).collect())
}

#[cfg(test)]
mod incremental_escape_tests {
    use super::*;

    #[test]
    fn single_edits_match_clean_analysis_on_three_node_graphs() {
        let nodes = [AllocationKind::Class, AllocationKind::Struct, AllocationKind::Closure];
        for g in 0..512_u16 {
            let edges_for = |bits: u16| -> Vec<(usize, usize)> {
                (0..9).filter(|&i| bits & (1 << i) != 0)
                    .map(|i| (i / 3, i % 3)).collect()
            };
            let old_edges = edges_for(g);
            for s in 0..8_u8 {
                let roots_for = |bits: u8| -> Vec<(usize, Boundary)> {
                    (0..3).filter(|&i| bits & (1 << i) != 0)
                        .map(|i| (i, Boundary::Return)).collect()
                };
                let old_roots = roots_for(s);
                for coverage in [Coverage::CompleteGraph, Coverage::PartialGraph] {
                    let old_ranks = generate_exposure_certificate(&nodes, &old_edges,
                        &old_roots, coverage).unwrap();
                    for edit in 0..13 {
                        let (new_edges, new_roots, new_coverage) = if edit < 9 {
                            (edges_for(g ^ (1 << edit)), old_roots.clone(), coverage)
                        } else if edit < 12 {
                            (old_edges.clone(), roots_for(s ^ (1 << (edit - 9))), coverage)
                        } else {
                            (old_edges.clone(), old_roots.clone(),
                                if coverage == Coverage::CompleteGraph {
                                    Coverage::PartialGraph
                                } else {
                                    Coverage::CompleteGraph
                                })
                        };
                        let updated = update_exposure_reference(&nodes, &old_edges,
                            &old_roots, coverage, &old_ranks, &new_edges, &new_roots,
                            new_coverage).unwrap();
                        assert_eq!(updated, analyze(&nodes, &new_edges, &new_roots,
                            new_coverage).unwrap());
                    }
                }
            }
        }
    }

    #[test]
    fn removing_last_cycle_seed_clears_bits_but_preserves_other_incoming_facts() {
        let nodes = [AllocationKind::Closure, AllocationKind::CaptureCell,
            AllocationKind::Struct, AllocationKind::Class];
        let edges = [(0, 1), (1, 0), (2, 1)];
        let old_roots = [(0, Boundary::Return), (2, Boundary::Deferred)];
        let new_roots = [(2, Boundary::Deferred)];
        let coverage = Coverage::CompleteGraph;
        let ranks = generate_exposure_certificate(&nodes, &edges, &old_roots, coverage).unwrap();
        let actual = update_exposure_reference(&nodes, &edges, &old_roots, coverage,
            &ranks, &edges, &new_roots, coverage).unwrap();
        assert_eq!(actual, analyze(&nodes, &edges, &new_roots, coverage).unwrap());
        assert!(actual[..3].iter().all(|e| e.may_reach(Boundary::Deferred)
            && !e.may_reach(Boundary::Return)));
        assert!(actual[3].local_candidate());
        assert!(update_exposure_reference(&nodes, &edges, &old_roots, coverage,
            &ranks, &[(0, 4)], &new_roots, coverage).is_err());
        let mut bad = ranks;
        bad[0][0] = None;
        assert!(update_exposure_reference(&nodes, &edges, &old_roots, coverage,
            &bad, &edges, &new_roots, coverage).is_err());
    }
}
