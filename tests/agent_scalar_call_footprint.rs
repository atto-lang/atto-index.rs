use atto_index::agent_scalar_rewrite::correlate_footprint;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
fn hash(b:&[u8])->String{format!("{:x}",Sha256::digest(b))}
fn pin(r:&mut Value){r["expected"]["receipt_sha256"]=json!(hash(&serde_json::to_vec(&r["receipt"]).unwrap()));}
fn fixture()->Value{
    let source="fnc leaf(int x):int{return x+1;} fnc main():int{return leaf(41);}";
    let expected=json!({"unit":"main.atto","compiler":"atto-source.rs","compiler_version":"0.2.0","compiler_git_sha":"a".repeat(40),"backend":"wasm","target":"wasm32-browser","source_sha256":hash(source.as_bytes()),"cfg_sha256":"b".repeat(64),"guest_sha256":"c".repeat(64)});
    let mut p=expected.clone();
    for(k,v)in json!({"schema":"atto-scalar-call-footprint-v1","mode":"closed-browser-posix-v1","compliance":"NOT_VERIFIED","can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false,
        "callables":[{"name":"leaf","params":["int"],"ret":"int","calls":[],"reachable_callables":[],"checked_arithmetic_sites":1,"loop_sites":0,"transitive_checked_arithmetic":true,"transitive_loop":false,"self_reachable":false,"returns":[{"block":"b0","destination":"leaf"}]},
        {"name":"main","params":[],"ret":"int","calls":[{"block":"b0","value":1,"target":"leaf"}],"reachable_callables":["leaf"],"checked_arithmetic_sites":0,"loop_sites":0,"transitive_checked_arithmetic":true,"transitive_loop":false,"self_reachable":false,"returns":[{"block":"b0","destination":"main"}]}]}).as_object().unwrap(){p[k]=v.clone();}
    let mut r=json!({"source":source,"expected":expected,"receipt":p});pin(&mut r);r
}
#[test]
fn closure_and_authority_are_checked(){
    let r=fixture();let report=correlate_footprint(&r).unwrap();
    assert_eq!(report["state"],"DECLARED_FOOTPRINT_MATCH");
    assert_eq!(report["semantic_equivalence_verified"],false);
    for (key,v) in [("reachable_callables",json!([])),("transitive_checked_arithmetic",json!(false)),
        ("transitive_loop",json!(true)),("self_reachable",json!(true)),("returns",json!([{"block":"b0","destination":"leaf"}])),
        ("calls",json!([{"block":"b0","value":1,"target":"missing"}]))]{
        let mut b=r.clone();b["receipt"]["callables"][1][key]=v;pin(&mut b);assert!(correlate_footprint(&b).is_err(),"{key}");
    }
    let mut b=r.clone();b["receipt"]["can_apply_fixes"]=json!(true);pin(&mut b);assert!(correlate_footprint(&b).is_err());
    let mut b=r.clone();b["source"]=json!("changed");assert!(correlate_footprint(&b).is_err());
    assert_eq!(atto_index::agent_profile::discovery_tool("atto_index_agent_scalar_call_footprint",&r).unwrap().unwrap(),report);
    let out=std::process::Command::new(env!("CARGO_BIN_EXE_atto-index")).arg("agent-scalar-call-footprint").arg(r.to_string()).output().unwrap();
    assert!(out.status.success());assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(),report);
}
#[test]
fn recursive_closure_is_not_purity_or_termination(){
    let mut r=fixture();
    r["receipt"]["callables"][0]["calls"]=json!([{"block":"b0","value":2,"target":"leaf"}]);
    r["receipt"]["callables"][0]["reachable_callables"]=json!(["leaf"]);
    r["receipt"]["callables"][0]["self_reachable"]=json!(true);pin(&mut r);
    let p=correlate_footprint(&r).unwrap();assert_eq!(p["callables"][1]["self_reachable"],false);
    assert_eq!(p["semantic_equivalence_verified"],false);
}
