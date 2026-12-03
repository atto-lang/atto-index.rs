//! Conservative reference propagation over an already checked retention graph.
//! This is not a producer, a lifetime checker, or permission to optimize.
use std::collections::VecDeque;

pub const MAX_NODES: usize = 65_536;
pub const MAX_EDGES: usize = 262_144;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Class,
    Struct,
    Closure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Destination {
    Return = 1,
    LongerLivedStore = 2,
    Deferred = 4,
    Continuation = 8,
    CrossActor = 16,
    Foreign = 32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    destinations: u8,
    unknown: bool,
}

impl Summary {
    pub fn possible(self, destination: Destination) -> bool {
        self.destinations & destination as u8 != 0
    }

    pub fn unknown(self) -> bool {
        self.unknown
    }

    /// Only relative to the supplied graph and queried region.
    /// Never proves producer completeness or placement legality.
    pub fn no_escape_in_model(self) -> bool {
        self.destinations == 0 && !self.unknown
    }

    fn join(&mut self, other: Self) -> bool {
        let before = *self;
        self.destinations |= other.destinations;
        self.unknown |= other.unknown;
        *self != before
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub kind: Kind,
    pub incomplete: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Retains {
    pub holder: usize,
    pub referent: usize,
}

/// Edges point from a retaining value/environment to retained backing storage.
/// Aliases must be represented by both directions where appropriate. Scalar
/// copies/derivations are not retain edges. Missing dependencies must set
/// graph_complete=false; the caller cannot infer completeness from an empty list.
pub fn analyze(
    nodes: &[Node],
    edges: &[Retains],
    seeds: &[(usize, Destination)],
    graph_complete: bool,
) -> Result<Vec<Summary>, &'static str> {
    if nodes.len() > MAX_NODES || edges.len() > MAX_EDGES || seeds.len() > MAX_EDGES {
        return Err("escape graph budget exceeded");
    }
    let mut outgoing = vec![Vec::new(); nodes.len()];
    for edge in edges {
        if edge.holder >= nodes.len() || edge.referent >= nodes.len() {
            return Err("invalid retention endpoint");
        }
        outgoing[edge.holder].push(edge.referent);
    }
    // Without verified graph completeness, any missing edge may conceal a
    // retaining path. Conservatively mark every node unknown.
    let incomplete = !graph_complete || nodes.iter().any(|node| node.incomplete);
    let mut result = vec![Summary { destinations: 0, unknown: incomplete }; nodes.len()];
    for &(id, destination) in seeds {
        let value = result.get_mut(id).ok_or("invalid escape seed")?;
        value.destinations |= destination as u8;
    }
    let mut queue: VecDeque<usize> = (0..nodes.len()).collect();
    let mut queued = vec![true; nodes.len()];
    while let Some(holder) = queue.pop_front() {
        queued[holder] = false;
        let summary = result[holder];
        for &referent in &outgoing[holder] {
            if result[referent].join(summary) && !queued[referent] {
                queue.push_back(referent);
                queued[referent] = true;
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes() -> [Node; 3] {
        [Kind::Class, Kind::Struct, Kind::Closure].map(|kind| Node {
            kind,
            incomplete: false,
        })
    }

    #[test]
    fn nested_capture_and_aggregate_retention() {
        let edges = [
            Retains { holder: 2, referent: 1 },
            Retains { holder: 1, referent: 0 },
        ];
        let result = analyze(&nodes(), &edges, &[(2, Destination::Return)], true).unwrap();
        assert!(result.iter().all(|x| x.possible(Destination::Return)));
        let result = analyze(&nodes(), &edges, &[(0, Destination::Deferred)], true).unwrap();
        assert!(result[0].possible(Destination::Deferred));
        assert!(result[1].no_escape_in_model());
        assert!(result[2].no_escape_in_model());
    }

    #[test]
    fn incomplete_graph_never_certifies_no_escape() {
        let mut n = nodes();
        n[0].incomplete = true;
        for result in [
            analyze(&n, &[], &[], true).unwrap(),
            analyze(&nodes(), &[], &[], false).unwrap(),
        ] {
            assert!(result.iter().all(|x| x.unknown() && !x.no_escape_in_model()));
        }
    }

    #[test]
    fn malformed_graph_rejects() {
        assert!(analyze(&nodes(), &[Retains { holder: 0, referent: 3 }], &[], true).is_err());
        assert!(analyze(&nodes(), &[], &[(3, Destination::Return)], true).is_err());
        assert!(analyze(&[], &[], &[(0, Destination::Return)], true).is_err());
    }

    #[test]
    fn exhaustive_three_node_reachability() {
        // Independent Floyd-Warshall oracle for every directed graph, including
        // cycles/self loops, and every pair of destination seed subsets.
        for mask in 0_u16..512 {
            let mut edges = Vec::new();
            let mut reach = [[false; 3]; 3];
            for (i, row) in reach.iter_mut().enumerate() {
                for (j, cell) in row.iter_mut().enumerate() {
                    if mask & (1 << (3 * i + j)) != 0 {
                        edges.push(Retains { holder: i, referent: j });
                        *cell = true;
                    }
                    if i == j {
                        *cell = true;
                    }
                }
            }
            for k in 0..3 {
                let via = reach[k];
                for row in &mut reach {
                    if row[k] {
                        for (cell, reachable) in row.iter_mut().zip(via) {
                            *cell |= reachable;
                        }
                    }
                }
            }
            for return_mask in 0_u8..8 {
                for deferred_mask in 0_u8..8 {
                    let mut seeds = Vec::new();
                    for i in 0..3 {
                        if return_mask & (1 << i) != 0 {
                            seeds.push((i, Destination::Return));
                        }
                        if deferred_mask & (1 << i) != 0 {
                            seeds.push((i, Destination::Deferred));
                        }
                    }
                    let result = analyze(&nodes(), &edges, &seeds, true).unwrap();
                    for (j, summary) in result.iter().enumerate() {
                        let returned = (0..3).any(|i| return_mask & (1 << i) != 0 && reach[i][j]);
                        let deferred = (0..3).any(|i| deferred_mask & (1 << i) != 0 && reach[i][j]);
                        assert_eq!(summary.possible(Destination::Return), returned);
                        assert_eq!(summary.possible(Destination::Deferred), deferred);
                        assert_eq!(summary.no_escape_in_model(), !returned && !deferred);
                    }
                }
            }
        }
    }
}
