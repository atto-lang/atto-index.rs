use atto_index::agent_scalar_rewrite::correlate;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
fn hash(b:&[u8])->String{format!("{:x}",Sha256::digest(b))}
fn pin(r:&mut Value){r["expected"]["receipt_sha256"]=json!(hash(&serde_json::to_vec(&r["receipt"]).unwrap()));}
fn fixture()->Value{
    let a="fnc main():int{return 42;}";
    let b="fnc main(): int { return 42; }";
    let e=json!({"unit":"main.atto","compiler":"atto-source.rs","compiler_version":"0.2.0","compiler_git_sha":"a".repeat(40),"backend":"wasm","target":"wasm32-browser"});
    let mut p=e.clone();
    for (key,val) in json!({"schema":"atto-scalar-rewrite-comparison-v1","mode":"closed-browser-posix-v1",
        "before_source_sha256":hash(a.as_bytes()),"after_source_sha256":hash(b.as_bytes()),
        "before_cfg_sha256":"b".repeat(64),"after_cfg_sha256":"b".repeat(64),"before_guest_sha256":"c".repeat(64),"after_guest_sha256":"c".repeat(64),
        "cfg_equal":true,"guest_equal":true,"state":"IDENTICAL_PROJECTION_AND_GUEST","compliance":"NOT_VERIFIED",
        "can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false}).as_object().unwrap(){p[key]=val.clone();}
    let mut r=json!({"before_source":a,"after_source":b,"expected":e,"receipt":p});pin(&mut r);r
}
#[test]
fn declared_comparison_never_authorizes(){
    let r=fixture();let p=correlate(&r).unwrap();
    assert_eq!(p["state"],"DECLARED_COMPARISON_MATCH");
    assert_eq!(p["semantic_equivalence_verified"],false);
    assert_eq!(p["can_apply_fixes"],false);
    assert_eq!(atto_index::agent_profile::discovery_tool("atto_index_agent_scalar_rewrite",&r).unwrap().unwrap(),p);
    let out=std::process::Command::new(env!("CARGO_BIN_EXE_atto-index")).arg("agent-scalar-rewrite").arg(r.to_string()).output().unwrap();
    assert!(out.status.success());assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(),p);
}
#[test]
fn rejects_mismatch_even_with_recomputed_digest(){
    let r=fixture();
    for (key,value) in [("state",json!("DIFFERENT_PROJECTION_OR_GUEST")),("cfg_equal",json!(false)),("guest_equal",json!(false)),
        ("after_cfg_sha256",json!("d".repeat(64))),("after_source_sha256",json!("d".repeat(64))),
        ("mode",json!("other")),("can_apply_fixes",json!(true)),("compliance",json!("PASS")),("compiler_git_sha",json!("d".repeat(40))]{
        let mut b=r.clone();b["receipt"][key]=value;pin(&mut b);assert!(correlate(&b).is_err(),"{key}");
    }
    let mut b=r.clone();b["after_source"]=json!("changed");assert!(correlate(&b).is_err());
    let mut b=r.clone();b["receipt"]["after_guest_sha256"]=json!("d".repeat(64));
    b["receipt"]["guest_equal"]=json!(false);b["receipt"]["state"]=json!("DIFFERENT_PROJECTION_OR_GUEST");pin(&mut b);
    assert_eq!(correlate(&b).unwrap()["declared_comparison"],"DIFFERENT_PROJECTION_OR_GUEST");
}
