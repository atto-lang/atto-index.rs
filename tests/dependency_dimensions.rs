use atto_index::dependencies::{
    round_frontier, verify_dimension_transition, Dependency, Dimension, Entry, Fingerprints,
    Manifest,
};
use std::collections::{BTreeMap, BTreeSet};

fn fingerprints(bits: u8) -> Fingerprints {
    Fingerprints::new(&[bits & 1], &[(bits >> 1) & 1], &[(bits >> 2) & 1])
}

fn entry(bits: u8) -> Entry {
    Entry {
        fingerprints: fingerprints(bits),
        dependencies: BTreeSet::new(),
    }
}

fn consumed(f: &Fingerprints, d: Dimension) -> String {
    match d {
        Dimension::Interface => f.interface.clone(),
        Dimension::Implementation => f.implementation.clone(),
        Dimension::Analysis => f.analysis.clone(),
    }
}

fn fixture(mask: u8, bits: u8) -> Manifest {
    let mut m = Manifest::from([
        ("provider".into(), entry(bits)),
        ("consumer".into(), entry(0)),
        ("unrelated".into(), entry(0)),
    ]);
    let p = fingerprints(bits);
    for (i, dimension) in [
        Dimension::Interface,
        Dimension::Implementation,
        Dimension::Analysis,
    ]
    .into_iter()
    .enumerate()
    {
        if mask & (1 << i) != 0 {
            m.get_mut("consumer")
                .unwrap()
                .dependencies
                .insert(Dependency {
                    target: "provider".into(),
                    dimension,
                    consumed: consumed(&p, dimension),
                });
        }
    }
    m
}

#[test]
fn exhaustive_dimension_frontier_matches_bit_oracle() {
    let mut count = 0;
    for mask in 0..8 {
        for before in 0..8 {
            let old = fixture(mask, before);
            for after in 0..8 {
                let changes = BTreeMap::from([("provider".into(), Some(fingerprints(after)))]);
                let pending = round_frontier(&old, &changes).unwrap();
                assert_eq!(pending.contains("consumer"), mask & (before ^ after) != 0);
                assert!(!pending.contains("provider"));
                assert!(!pending.contains("unrelated"));
                count += 1;
            }
            let deleted = BTreeMap::from([("provider".into(), None)]);
            let pending = round_frontier(&old, &deleted).unwrap();
            assert_eq!(pending.contains("consumer"), mask != 0);
            count += 1;
        }
    }
    assert_eq!(count, 576);
}

#[test]
fn body_change_does_not_require_interface_only_consumer() {
    let old = fixture(1, 0);
    let new = fixture(1, 2);
    let receipts = BTreeSet::from(["provider".into()]);
    assert_eq!(
        verify_dimension_transition(&old, &new, &receipts).unwrap(),
        receipts
    );
    let old = fixture(2, 0);
    let new = fixture(2, 2);
    assert!(verify_dimension_transition(&old, &new, &receipts).is_err());
    let all = BTreeSet::from(["provider".into(), "consumer".into()]);
    assert_eq!(verify_dimension_transition(&old, &new, &all).unwrap(), all);
}

#[test]
fn invalid_or_stale_inputs_fail_closed() {
    let old = fixture(1, 0);
    let mut stale = old.clone();
    stale.get_mut("provider").unwrap().fingerprints = fingerprints(1);
    assert!(verify_dimension_transition(&old, &stale, &BTreeSet::new()).is_err());
    assert!(round_frontier(&stale, &BTreeMap::new()).is_err());
    assert!(round_frontier(&old, &BTreeMap::from([("missing".into(), None)])).is_err());
    let mut invalid = fingerprints(1);
    invalid.interface = "not-a-digest".into();
    assert!(round_frontier(&old, &BTreeMap::from([("provider".into(), Some(invalid))])).is_err());
}

// Same bounded cohort as the independent SQL oracle, but call the actual
// Rust planner. One dimension per ordered non-self pair in this cohort;
// the existing two-node tests cover simultaneous dimensions on one pair.
#[test]
fn exhaustive_three_declaration_dimension_frontiers() {
    let names = ["a", "b", "c"];
    let dims = [Dimension::Interface, Dimension::Implementation, Dimension::Analysis];
    let edges: Vec<_> = names.iter().flat_map(|&a|
        names.iter().filter(move |&&b| a != b).map(move |&b| (a, b))
    ).collect();
    let fps: Vec<_> = (0..8).map(fingerprints).collect();
    let mut scenarios = Vec::new();
    for name in names {
        for mask in 0..8u8 {
            scenarios.push(BTreeMap::from([(name, Some(mask))]));
        }
        scenarios.push(BTreeMap::from([(name, None)]));
    }
    for i in 0..names.len() {
        for j in i + 1..names.len() {
            scenarios.push(BTreeMap::from([(names[i], Some(1)), (names[j], Some(6))]));
        }
    }
    assert_eq!(scenarios.len(), 30);
    let mut count = 0;
    for graph in 0..4096usize {
        let mut old: Manifest = names.iter().map(|&n| (n.to_owned(), entry(0))).collect();
        let mut selected = Vec::new();
        for (i, &(owner, target)) in edges.iter().enumerate() {
            let label = (graph >> (2 * i)) & 3;
            if label == 0 {
                continue;
            }
            let d = label - 1;
            old.get_mut(owner).unwrap().dependencies.insert(Dependency {
                target: target.into(),
                dimension: dims[d],
                consumed: consumed(&fps[0], dims[d]),
            });
            selected.push((owner, target, d));
        }
        for scenario in &scenarios {
            let replacements: BTreeMap<String, Option<Fingerprints>> = scenario.iter()
                .map(|(&n, &mask)| (n.to_owned(), mask.map(|m| fps[usize::from(m)].clone())))
                .collect();
            let mut expected = BTreeSet::new();
            for &(owner, target, d) in &selected {
                if scenario.contains_key(owner) {
                    continue;
                }
                if let Some(mask) = scenario.get(target) {
                    if mask.is_none_or(|m| m & (1 << d) != 0) {
                        expected.insert(owner.to_owned());
                    }
                }
            }
            assert_eq!(round_frontier(&old, &replacements).unwrap(), expected,
                       "graph {graph}, scenario {scenario:?}");
            count += 1;
        }
    }
    assert_eq!(count, 122_880);
}
