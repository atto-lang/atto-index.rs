//! Exact output from the Java #3402 standalone encoder, using a synthetic
//! graph and this repository's existing call/site fixtures. This is a
//! cross-language wire regression, not checked-source or guest parity.
use atto_index::{
    error_call_sidecar::CallInventory,
    error_flow_reference::{BoundaryKind,PartialPathInventory},
    error_obligation_reference::{Finding,PathObligations},
    error_site_sidecar::Profile,
};
use std::collections::BTreeSet;

const PATH:&str=concat!(
    "atto-path-outcomes-v1\tba43d82187962b9ba5a06fe553da3f96044bd2d2f0e9e6f9fd164d07f237be07\t0\t0\tCLOSED\tPARTIAL\n",
    "N\t0\tSTEP\t1\t2\nN\t1\tRETURN\nN\t2\tTHROW\t1\t3\t4\nN\t3\tPROPAGATE\nN\t4\tGAP\nZ\t5\t5\n");
const OBLIGATIONS:&str=concat!(
    "atto-path-obligations-v1\td84f254b83ba61115ffb198bfc9982b9661339bbacbb503b798ae563b54fc6ff\tPARTIAL\n",
    "O\t0\t2\tTHROW\t3d34c526461d6b7e8bbf7595bc0b933c7e81479fdf6a2029bdbda1e436ef6639\n",
    "N\t0\tPASS\nN\t1\tRETURN\nN\t2\tISSUE\t0\nN\t3\tTRANSFER\t0\nN\t4\tGAP\nZ\t1\t5\n");
#[test]
fn java_emitted_wire_preserves_pending_error_and_unknown_branch(){
    let calls=CallInventory::decode(
        include_bytes!("fixtures/error-calls-sites-v1.tsv"),
        include_bytes!("fixtures/error-calls-v1.tsv"),
        b"fixture\n","src/calls.atto",Profile::Compatibility).unwrap();
    let root=calls.lexical().sites()[0].key.clone();
    let parent=PartialPathInventory::decode(PATH.as_bytes(),&calls,&root,BoundaryKind::Closed).unwrap();
    let inv=PathObligations::decode(OBLIGATIONS.as_bytes(),&parent).unwrap();
    assert_eq!(inv.origin_nodes(),&[2]);
    let r=inv.report(128).unwrap();
    assert_eq!(r.findings,BTreeSet::from([Finding::ReturnWithoutLive,
        Finding::OutstandingAtReturn,Finding::ClosedTransfer,Finding::Gap]));
    let outstanding=r.witnesses.iter().find(|w|w.finding==Finding::OutstandingAtReturn).unwrap();
    assert_eq!(outstanding.nodes,Some(vec![0,2,1]));
    assert_eq!(outstanding.pending_slots,vec![0]);
    let escape=r.witnesses.iter().find(|w|w.finding==Finding::ClosedTransfer).unwrap();
    assert_eq!(escape.nodes,Some(vec![0,2,3]));
    assert!(!r.complete&&!r.proof_available);
    for bad in [OBLIGATIONS.replace("N\t2\tISSUE\t0","N\t2\tPASS"),
        OBLIGATIONS.replace("N\t3\tTRANSFER\t0","N\t3\tGAP"),
        OBLIGATIONS.replace(parent.wire_sha256(),&"0".repeat(64))]{
        assert!(PathObligations::decode(bad.as_bytes(),&parent).is_err());
    }
}
