//! Reference acceptance model for #216. Not wired to the production store.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Scope = (&'static str, &'static str);
type Span = (Scope, &'static str, u32);
type Edge = (Span, &'static str);

fn indexes(edges: &[Edge]) -> (BTreeMap<Span, BTreeSet<&'static str>>, BTreeMap<&'static str, BTreeSet<Span>>) {
    let mut forward = BTreeMap::<_, BTreeSet<_>>::new();
    let mut reverse = BTreeMap::<_, BTreeSet<_>>::new();
    for &(span, code) in edges {
        forward.entry(span).or_default().insert(code);
        reverse.entry(code).or_default().insert(span);
    }
    (forward, reverse)
}

// Conservative reverse closure over already-selected semantic dependency edges.
fn affected(changed: &[Scope], dependencies: &[(Scope, Scope)]) -> BTreeSet<Scope> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from(changed.to_vec());
    while let Some(scope) = queue.pop_front() {
        if seen.insert(scope) {
            for &(consumer, provider) in dependencies {
                if provider == scope {
                    queue.push_back(consumer);
                }
            }
        }
    }
    seen
}

#[test]
fn diagnostic_edges_are_many_to_many() {
    let a = (("pkg.a", "worker"), "a.atto", 42);
    let b = (("pkg.b", "worker"), "b.atto", 42);
    let (forward, reverse) = indexes(&[(a, "E_A"), (a, "E_B"), (b, "E_A"), (a, "E_A")]);
    assert_eq!(forward[&a], BTreeSet::from(["E_A", "E_B"]));
    assert_eq!(reverse["E_A"], BTreeSet::from([a, b]));
    for (span, codes) in forward {
        for code in codes {
            assert!(reverse[code].contains(&span));
        }
    }
}

#[test]
fn reverse_invalidation_terminates_and_preserves_unrelated_scopes() {
    let a = ("pkg.a", "worker");
    let b = ("pkg.a", "consumer");
    let c = ("pkg.b", "consumer");
    let unrelated = ("pkg.c", "worker");
    let result = affected(&[a], &[(b, a), (c, b), (a, c), (unrelated, unrelated)]);
    assert_eq!(result, BTreeSet::from([a, b, c]));
    assert!(!result.contains(&unrelated));
    assert!(affected(&[], &[(a, b)]).is_empty());
}
