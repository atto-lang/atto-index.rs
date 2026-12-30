//! Source-free expected wire contract for the Rust single-root producer.
//! These bytes model atto-source.rs #1692/#1695; they are not executed
//! compiler output. Compare dense and sparse consumers only on their shared
//! issue-only subset. Neither encoding authenticates a nominal identity.
use atto_index::{
    error_call_sidecar::CallInventory,
    error_flow_reference::{BoundaryKind, PartialPathInventory, RecoverableEvent},
    error_obligation_reference::{Finding, PathObligations},
    error_obligation_sidecar::Inventory as SparseInventory,
    error_site_sidecar::Profile,
    update::hex_sha256,
};
use std::collections::BTreeSet;

const UNIT: &str = "src/main.atto";
fn modeled_bundle(source: &str, channel: Option<&str>) -> (String, String, String, String, String) {
    let source_sha = hex_sha256(source.as_bytes());
    let mut sites = format!("atto-error-sites-v1\t{UNIT}\t{source_sha}\tCOMPATIBILITY\tPARTIAL\nF\t0\t0\t0\t6d61696e\nN\t-1\tROOT\nN\t0\tGAP\n");
    if let Some(ch) = channel {
        sites.push_str(&format!("N\t0\t{ch}\n"));
    }
    sites.push_str(&format!(
        "E\nZ\t1\t{}\n",
        2 + usize::from(channel.is_some())
    ));
    let calls = format!(
        "atto-error-calls-v1\t{}\tPARTIAL\nZ\t0\n",
        hex_sha256(sites.as_bytes())
    );
    let graph = hex_sha256(calls.as_bytes());
    let paths = if let Some(ch) = channel {
        format!("atto-path-outcomes-v1\t{graph}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tSTEP\t1\t2\nN\t1\tGAP\nN\t2\t{ch}\t1\t3\nN\t3\tPROPAGATE\nZ\t4\t4\n")
    } else {
        format!("atto-path-outcomes-v1\t{graph}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tRETURN\nZ\t1\t0\n")
    };
    let path = hex_sha256(paths.as_bytes());
    let nominal = hex_sha256(
        format!("atto-rust-unverified-constructor-v1\n{source_sha}\nError\n").as_bytes(),
    );
    let dense = if let Some(ch) = channel {
        format!("atto-path-obligations-v1\t{path}\tPARTIAL\nO\t0\t2\t{ch}\t{nominal}\nN\t0\tPASS\nN\t1\tGAP\nN\t2\tISSUE\t0\nN\t3\tTRANSFER\t0\nZ\t1\t4\n")
    } else {
        format!("atto-path-obligations-v1\t{path}\tPARTIAL\nN\t0\tRETURN\nZ\t0\t1\n")
    };
    let sparse = if channel.is_some() {
        format!("atto-error-obligations-v1\t{path}\tPARTIAL\nS\t0\t2\t{nominal}\nA\t3\tTRANSFER\t0\nZ\t1\t1\n")
    } else {
        format!("atto-error-obligations-v1\t{path}\tPARTIAL\nZ\t0\t0\n")
    };
    (sites, calls, paths, dense, sparse)
}

#[test]
fn modeled_rust_root_wire_preserves_channels_findings_and_display_budgets() {
    for (source, channel) in [
        ("fnc main(): int { return 42; }", None),
        (
            "fnc main(): int { throw Error(\"failure\"); }",
            Some("THROW"),
        ),
        (
            "fnc main(): int { raise Error(\"failure\"); }",
            Some("RAISE"),
        ),
    ] {
        let (sites, calls, paths, dense, sparse) = modeled_bundle(source, channel);
        let graph = CallInventory::decode(
            sites.as_bytes(),
            calls.as_bytes(),
            source.as_bytes(),
            UNIT,
            Profile::Compatibility,
        )
        .unwrap();
        let root = graph.lexical().sites()[0].key.clone();
        let parent =
            PartialPathInventory::decode(paths.as_bytes(), &graph, &root, BoundaryKind::Closed)
                .unwrap();
        let d = PathObligations::decode(dense.as_bytes(), &parent).unwrap();
        let s = SparseInventory::decode(sparse.as_bytes(), &parent).unwrap();
        assert_eq!(d.origin_nodes(), s.event_nodes());
        assert_eq!(d.obligations(), s.obligations());
        assert_ne!(d.wire_sha256(), s.wire_sha256()); // Different formats, not aliases.
        assert_eq!(d.parent_sha256(), s.path_sha256());
        let full = d.report(128).unwrap();
        if let Some(ch) = channel {
            assert_eq!(d.origin_nodes(), &[2]);
            assert_eq!(
                d.obligations()[0].channel,
                if ch == "THROW" {
                    RecoverableEvent::Throw
                } else {
                    RecoverableEvent::Raise
                }
            );
            assert_eq!(
                full.findings,
                BTreeSet::from([Finding::Gap, Finding::ClosedTransfer])
            );
            assert_eq!(full.reachable_states, 5);
            let w = full
                .witnesses
                .iter()
                .find(|w| w.finding == Finding::ClosedTransfer)
                .unwrap();
            assert_eq!(w.nodes, Some(vec![0, 2, 3]));
            assert_eq!(w.pending_slots, vec![0]);
            assert!(parent.candidates().unwrap().forbidden_escape);
        } else {
            assert_eq!(full.findings, BTreeSet::from([Finding::ReturnWithoutLive]));
            assert_eq!(full.reachable_states, 1);
            assert!(parent.candidates().unwrap().happy_return);
        }
        for budget in 1..=128 {
            let actual = d.report(budget).unwrap();
            assert_eq!(actual, s.analyze(budget).unwrap());
            assert_eq!(actual.findings, full.findings);
            assert_eq!(actual.reachable_states, full.reachable_states);
            assert!(!actual.complete && !actual.proof_available);
        }
        assert!(PathObligations::decode(sparse.as_bytes(), &parent).is_err());
        assert!(SparseInventory::decode(dense.as_bytes(), &parent).is_err());
        assert!(CallInventory::decode(
            sites.as_bytes(),
            calls.as_bytes(),
            format!("{source}\n").as_bytes(),
            UNIT,
            Profile::Compatibility
        )
        .is_err());
        assert!(PartialPathInventory::decode(
            paths.as_bytes(),
            &graph,
            &root,
            BoundaryKind::Callable
        )
        .is_err());
        assert!(PathObligations::decode(
            dense
                .replace(parent.wire_sha256(), &"0".repeat(64))
                .as_bytes(),
            &parent
        )
        .is_err());
        assert!(SparseInventory::decode(
            sparse
                .replace(parent.wire_sha256(), &"0".repeat(64))
                .as_bytes(),
            &parent
        )
        .is_err());
    }
}

#[test]
fn sparse_format_does_not_silently_erase_dense_trap_conversion() {
    let source = "fnc main(): int { throw Error(\"failure\"); }";
    let (sites, calls, _, _, _) = modeled_bundle(source, Some("THROW"));
    let g = CallInventory::decode(
        sites.as_bytes(),
        calls.as_bytes(),
        source.as_bytes(),
        UNIT,
        Profile::Compatibility,
    )
    .unwrap();
    let root = g.lexical().sites()[0].key.clone();
    let path=format!("atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tTHROW\t1\nN\t1\tSTEP\t2\nN\t2\tRETURN\nZ\t3\t2\n",g.graph_sha256());
    let parent =
        PartialPathInventory::decode(path.as_bytes(), &g, &root, BoundaryKind::Closed).unwrap();
    let nominal = "a".repeat(64);
    let dense=format!("atto-path-obligations-v1\t{}\tPARTIAL\nO\t0\t0\tTHROW\t{nominal}\nN\t0\tISSUE\t0\nN\t1\tTRAP\t0\nN\t2\tRETURN\nZ\t1\t3\n",parent.wire_sha256());
    let sparse = format!(
        "atto-error-obligations-v1\t{}\tPARTIAL\nS\t0\t0\t{nominal}\nA\t1\tTRAP\t0\nZ\t1\t1\n",
        parent.wire_sha256()
    );
    assert!(SparseInventory::decode(sparse.as_bytes(), &parent).is_err());
    let d = PathObligations::decode(dense.as_bytes(), &parent).unwrap();
    let r = d.report(128).unwrap();
    let w = r
        .witnesses
        .iter()
        .find(|w| w.finding == Finding::OutstandingAtReturn)
        .unwrap();
    assert_eq!(w.pending_slots, vec![0]);
    assert_eq!(w.converted_slots, vec![0]);
}
