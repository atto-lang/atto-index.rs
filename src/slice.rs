//! Bounded, multi-relation semantic neighborhood queries.
use super::{invalid, nonempty, read_status, Edge, Index, Node, Result, Status};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Direction { Forward, Backward, Both }

#[derive(Debug, Serialize)]
pub struct GraphSlice {
    pub snapshot: Status,
    pub root: String,
    pub direction: Direction,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub examined_edges: usize,
    pub truncated: bool,
    pub semantics: &'static str,
}
impl Index {
    /// Returns the bounded neighborhood of a compiler-emitted node. Edges
    /// retain their original orientation and certainty, even when traversed
    /// backwards. This is graph reachability, not a proof of runtime flow.
    pub fn graph_slice(&mut self, root: &str, kinds: &[String], direction: Direction,
        max_depth: usize, max_nodes: usize, edge_budget: usize) -> Result<GraphSlice> {
        nonempty(root)?;
        if !(1..=16).contains(&kinds.len()) || !(1..=64).contains(&max_depth)
            || !(1..=4096).contains(&max_nodes) || !(1..=100000).contains(&edge_budget) {
            return Err(invalid("invalid graph slice budget or relation set"));
        }
        for kind in kinds { nonempty(kind)?; }
        let kinds: BTreeSet<_> = kinds.iter().collect();
        let tx = self.db.transaction()?;
        let snapshot = read_status(&tx)?;
        let mut seen = BTreeSet::from([root.to_owned()]);
        let mut pending = VecDeque::from([(root.to_owned(),0usize)]);
        let mut edges = Vec::new();
        let mut edge_ids = BTreeSet::new();
        let mut examined_edges = 0usize;
        let mut truncated = false;
        let mut nodes = Vec::new();
        {
            let mut node_stmt = tx.prepare("SELECT id,kind,name,evidence FROM nodes WHERE id=?1")?;
            let mut forward = tx.prepare("SELECT source,target,kind,certainty,evidence,owner FROM edges WHERE source=?1 AND kind=?2 ORDER BY target,owner,certainty,evidence LIMIT ?3")?;
            let mut backward = tx.prepare("SELECT source,target,kind,certainty,evidence,owner FROM edges WHERE target=?1 AND kind=?2 ORDER BY source,owner,certainty,evidence LIMIT ?3")?;
            if node_stmt.query_row([root], |_| Ok(())).optional()?.is_none() {
                return Err(invalid("unknown slice root"));
            }
            'walk: while let Some((id,depth)) = pending.pop_front() {
                for kind in &kinds {
                    for rev in [false,true] {
                        if (rev && matches!(direction,Direction::Forward))
                            || (!rev && matches!(direction,Direction::Backward)) { continue; }
                        let stmt = if rev { &mut backward } else { &mut forward };
                        // One lookahead detects omitted edges at a budget boundary.
                        let remaining = edge_budget - examined_edges;
                        let mut rows = stmt.query(params![id.as_str(),kind.as_str(),(remaining+1) as i64])?;
                        while let Some(row) = rows.next()? {
                            if examined_edges == edge_budget { truncated=true; break 'walk; }
                            examined_edges += 1;
                            let edge = Edge { source:row.get(0)?,target:row.get(1)?,kind:row.get(2)?,
                                certainty:row.get(3)?,evidence:row.get(4)? };
                            let owner:String=row.get(5)?;
                            let next = if rev { &edge.source } else { &edge.target };
                            if !seen.contains(next) {
                                if depth >= max_depth || seen.len() >= max_nodes {
                                    truncated=true; continue;
                                }
                                seen.insert(next.clone());
                                pending.push_back((next.clone(),depth+1));
                            }
                            let key=(owner,edge.source.clone(),edge.target.clone(),edge.kind.clone(),
                                edge.certainty.clone(),edge.evidence.clone());
                            if edge_ids.insert(key) { edges.push(edge); }
                        }
                    }
                }
            }
            // Include all discovered nodes, even if traversal was truncated.
            for id in seen {
                nodes.push(node_stmt.query_row([id], |r| Ok(Node{
                    id:r.get(0)?,kind:r.get(1)?,name:r.get(2)?,evidence:r.get(3)?
                }))?);
            }
        }
        tx.commit()?;
        Ok(GraphSlice { snapshot, root:root.into(), direction, nodes, edges, examined_edges,
            truncated, semantics:"bounded_compiler_fact_neighborhood_not_execution_proof" })
    }
}
