//! Exhaustive three-node graph regression over the actual bounded reference.
//! Independent Floyd-Warshall oracle (nonempty paths, no diagonal seed).
use atto_index::incremental_reachability::{Edge, EdgeChange, Reachability};
use std::collections::BTreeSet;

const N: usize = 3;
const E: usize = N * N;
fn edge(i: usize) -> Edge { ((i / N) as u16, (i % N) as u16) }
fn edges(mask: usize) -> impl Iterator<Item = Edge> {
    (0..E).filter(move |&i| mask & (1 << i) != 0).map(edge)
}
fn oracle(mask: usize) -> BTreeSet<Edge> {
    let mut table = [[false; N]; N];
    for (a,b) in edges(mask) { table[a as usize][b as usize] = true; }
    for k in 0..N {
        for i in 0..N {
            for j in 0..N {
                table[i][j] |= table[i][k] && table[k][j];
            }
        }
    }
    (0..E).map(edge).filter(|&(a,b)| table[a as usize][b as usize]).collect()
}

#[test]
fn exhaustive_single_and_distinct_double_edge_batches() {
    let mut cases = 0;
    for mask in 0..(1 << E) {
        let old = oracle(mask);
        let graph = Reachability::new(N, edges(mask)).unwrap();
        assert_eq!(graph.closure().collect::<BTreeSet<_>>(), old);
        // Each edge has three choices: absent from batch, add, remove.
        // Exhaust all single and unordered distinct double edges, both orders.
        let check = |changes: &[EdgeChange], next: usize| {
            let mut candidate = graph.clone();
            let delta = candidate.apply(changes).unwrap();
            let expected = oracle(next);
            assert_eq!(candidate.edges().collect::<BTreeSet<_>>(), edges(next).collect());
            assert_eq!(candidate.closure().collect::<BTreeSet<_>>(), expected);
            assert_eq!(delta.added, expected.difference(&old).copied().collect());
            assert_eq!(delta.removed, old.difference(&expected).copied().collect());
            let mut reversed = graph.clone();
            let reversed_changes: Vec<_> = changes.iter().rev().copied().collect();
            assert_eq!(reversed.apply(&reversed_changes).unwrap(), delta);
            assert_eq!(reversed, candidate);
        };
        let op = |i, add| if add { EdgeChange::Add(edge(i)) } else { EdgeChange::Remove(edge(i)) };
        let update = |m: usize, i, add| if add { m | (1 << i) } else { m & !(1 << i) };
        for i in 0..E {
            for a in [false,true] {
                check(&[op(i,a)], update(mask,i,a));
                cases += 1;
                for j in i+1..E {
                    for b in [false,true] {
                        check(&[op(i,a),op(j,b)],update(update(mask,i,a),j,b));
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 82_944);
}
