//! Expected Rust direct-event wire contract (#1692) and shared structural
//! consumer lane. The alternate Java-domain digest is a synthetic control,
//! not a Java-emitted bundle or proof of nominal identity equivalence.
use atto_index::{
    error_call_sidecar::CallInventory,
    error_flow_reference::{BoundaryKind,PartialPathInventory,RecoverableEvent},
    error_obligation_reference::{Finding,PathObligations},
    error_site_sidecar::Profile, update::hex_sha256,
};
use std::collections::BTreeSet;

#[test]
fn direct_event_wire_contract_preserves_channel_and_distinguishes_hint_domains(){
    for (spelling,channel,event) in [("throw","THROW",RecoverableEvent::Throw),("raise","RAISE",RecoverableEvent::Raise)]{
        let source=format!("fnc main(): int {{ {spelling} Error(\"failure\"); }}");
        let source_digest=hex_sha256(source.as_bytes());
        let sites=format!("atto-error-sites-v1\tsrc/main.atto\t{source_digest}\tCOMPATIBILITY\tPARTIAL\nF\t0\t0\t0\t6d61696e\nN\t-1\tROOT\nN\t0\tGAP\nN\t0\t{channel}\nE\nZ\t1\t3\n");
        let calls=format!("atto-error-calls-v1\t{}\tPARTIAL\nZ\t0\n",hex_sha256(sites.as_bytes()));
        let paths=format!("atto-path-outcomes-v1\t{}\t0\t0\tCLOSED\tPARTIAL\nN\t0\tSTEP\t1\t2\nN\t1\tGAP\nN\t2\t{channel}\t1\t3\nN\t3\tPROPAGATE\nZ\t4\t4\n",hex_sha256(calls.as_bytes()));
        let graph=CallInventory::decode(sites.as_bytes(),calls.as_bytes(),source.as_bytes(),"src/main.atto",Profile::Compatibility).unwrap();
        let root=graph.lexical().sites()[0].key.clone();
        let parent=PartialPathInventory::decode(paths.as_bytes(),&graph,&root,BoundaryKind::Closed).unwrap();
        assert_eq!(parent.events()[2],Some(event));
        let mut previous=None;
        for producer in ["rust","java"]{
            let hint=hex_sha256(format!("atto-{producer}-unverified-constructor-v1\n{source_digest}\nError\n").as_bytes());
            let obligations=format!("atto-path-obligations-v1\t{}\tPARTIAL\nO\t0\t2\t{channel}\t{hint}\nN\t0\tPASS\nN\t1\tGAP\nN\t2\tISSUE\t0\nN\t3\tTRANSFER\t0\nZ\t1\t4\n",hex_sha256(paths.as_bytes()));
            let inv=PathObligations::decode(obligations.as_bytes(),&parent).unwrap();
            assert_eq!(inv.origin_nodes(),&[2]);
            assert_eq!(inv.obligations()[0].channel,event);
            assert_eq!(inv.obligations()[0].nominal,hint);
            let report=inv.report(128).unwrap();
            assert_eq!(report.findings,BTreeSet::from([Finding::Gap,Finding::ClosedTransfer]));
            assert!(!report.complete&&!report.proof_available);
            if let Some(prior)=previous.replace(inv.wire_sha256().to_owned()){assert_ne!(prior,inv.wire_sha256());}
            let wrong=obligations.replace(&hint,&"not-a-digest");
            assert!(PathObligations::decode(wrong.as_bytes(),&parent).is_err());
        }
    }
}
