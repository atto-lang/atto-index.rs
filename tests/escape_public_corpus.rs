//! Executes the pinned public synthetic corpus against the actual index library.
//! This is not a compiler-produced graph or guest placement test.
use atto_index::escape_reference::{
    analyze, escape_graph_digest, explain_exposure, generate_exposure_certificate,
    verify_bound_exposure_certificate, AllocationKind, Boundary, Coverage,
    EscapeExplanation, EscapeSnapshotIdentity,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

const CORPUS: &str = include_str!("fixtures/escape-graph-parity-fixtures-v1.json");
const BOUNDARIES: [Boundary; 7] = [
    Boundary::Return, Boundary::LongerLivedStore, Boundary::Suspension,
    Boundary::ActorOrTask, Boundary::ForeignOrOpaque, Boundary::Unknown, Boundary::Deferred,
];

fn ordinal(value: &Value) -> usize {
    usize::try_from(value.as_u64().expect("nonnegative ordinal")).expect("ordinal fits usize")
}

#[test]
fn pinned_public_corpus_replays_actual_index_library() {
    let data: Value = serde_json::from_str(CORPUS).unwrap();
    assert_eq!(data["format"], "atto-escape-graph-fixtures-v1-proposed");
    let fixtures = data["fixtures"].as_array().unwrap();
    assert_eq!(fixtures.len(), 8);
    let mut count = 0;
    for case in fixtures {
        let name = case["id"].as_str().unwrap();
        let nodes: Vec<_> = case["kinds"].as_array().unwrap().iter().map(|v| match v.as_str() {
            Some("CLASS") => AllocationKind::Class,
            Some("STRUCT") => AllocationKind::Struct,
            Some("CLOSURE") => AllocationKind::Closure,
            Some("CAPTURE_CELL") => AllocationKind::CaptureCell,
            _ => panic!("unknown fixture allocation kind"),
        }).collect();
        let edges: Vec<_> = case["edges"].as_array().unwrap().iter().map(|v| {
            assert_eq!(v.as_array().unwrap().len(), 2);
            (ordinal(&v[0]), ordinal(&v[1]))
        }).collect();
        let roots: Vec<_> = case["roots"].as_array().unwrap().iter().map(|v| {
            assert_eq!(v.as_array().unwrap().len(), 2);
            let boundary = BOUNDARIES.iter().copied()
                .find(|b| u64::from(*b as u8) == v[1].as_u64().unwrap())
                .expect("known singleton boundary");
            (ordinal(&v[0]), boundary)
        }).collect();
        let coverage = if case["partial"].as_bool().unwrap() {
            Coverage::PartialGraph
        } else {
            Coverage::CompleteGraph
        };
        let expected = case["expected"].as_array().unwrap();
        assert_eq!(nodes.len(), expected.len());
        let stable_ids: Vec<[u8; 32]> = (0..nodes.len()).map(|i| {
            let mut h = Sha256::new();
            h.update(name.as_bytes());
            h.update((i as u32).to_be_bytes());
            h.finalize().into()
        }).collect();
        // Deliberately synthetic identity: never treat it as compiler provenance.
        let snapshot = EscapeSnapshotIdentity {
            source_manifest: Sha256::digest(CORPUS.as_bytes()).into(),
            producer_identity: [0x11; 32],
            analysis_scope: Sha256::digest(name.as_bytes()).into(),
        };
        let ranks = generate_exposure_certificate(&nodes, &edges, &roots, coverage).unwrap();
        let digest = escape_graph_digest(snapshot, &stable_ids, &nodes, &edges, &roots, coverage).unwrap();
        let checked = verify_bound_exposure_certificate(snapshot, &stable_ids, &nodes, &edges,
            &roots, coverage, digest, &ranks).unwrap();
        assert_eq!(checked, analyze(&nodes, &edges, &roots, coverage).unwrap(), "{name}");
        for (i, exposure) in checked.iter().enumerate() {
            let mask = expected[i].as_u64().unwrap();
            assert_eq!(exposure.kind, nodes[i], "{name}");
            assert_eq!(exposure.local_candidate(), mask == 0, "{name}");
            for boundary in BOUNDARIES {
                let present = mask & u64::from(boundary as u8) != 0;
                assert_eq!(exposure.may_reach(boundary), present, "{name}");
                let explanation = explain_exposure(&nodes, &edges, &roots, coverage,
                    &ranks, i, boundary).unwrap();
                match explanation {
                    EscapeExplanation::RetentionPath(path) => {
                        assert!(present, "{name}");
                        assert_eq!(path.last(), Some(&i), "{name}");
                        assert!(roots.contains(&(path[0], boundary)), "{name}");
                        assert!(path.windows(2).all(|w| edges.contains(&(w[0], w[1]))), "{name}");
                    }
                    EscapeExplanation::PartialCoverage => {
                        assert!(present && coverage == Coverage::PartialGraph
                            && boundary == Boundary::Unknown, "{name}");
                    }
                    EscapeExplanation::NoKnownPath { partial } => {
                        assert!(!present, "{name}");
                        assert_eq!(partial, coverage == Coverage::PartialGraph, "{name}");
                    }
                }
                count += 1;
            }
        }
        let mut stale = snapshot;
        stale.source_manifest[0] ^= 1;
        assert!(verify_bound_exposure_certificate(stale, &stable_ids, &nodes, &edges,
            &roots, coverage, digest, &ranks).is_err(), "{name}");
    }
    assert_eq!(count, 168);
}
