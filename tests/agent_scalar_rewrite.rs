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
        ("mode",json!("other")),("can_apply_fixes",json!(true)),("compliance",json!("PASS")),("compiler_git_sha",json!("d".repeat(40)))]{
        let mut b=r.clone();b["receipt"][key]=value;pin(&mut b);assert!(correlate(&b).is_err(),"{key}");
    }
    let mut b=r.clone();b["after_source"]=json!("changed");assert!(correlate(&b).is_err());
    let mut b=r.clone();b["receipt"]["after_guest_sha256"]=json!("d".repeat(64));
    b["receipt"]["guest_equal"]=json!(false);b["receipt"]["state"]=json!("DIFFERENT_PROJECTION_OR_GUEST");pin(&mut b);
    assert_eq!(correlate(&b).unwrap()["declared_comparison"],"DIFFERENT_PROJECTION_OR_GUEST");
}


fn pin_runtime(r:&mut Value){r["expected"]["observation_sha256"]=json!(hash(&serde_json::to_vec(&r["observation"]).unwrap()));}
fn runtime_fixture()->Value{
    let cmp=fixture();let p=&cmp["receipt"];
    let ret=json!({"kind":"returned","value":"4294967297"});
    let runtime=json!({"engine":"node-wasm","node":"22.1.0","v8":"12.4","timeout_ms":3000});
    let obs=json!({"schema":"atto-scalar-runtime-observation-v1","case_id":"full-width",
        "compiler_sha256":"f".repeat(64),"runtime":runtime,"comparison_sha256":cmp["expected"]["receipt_sha256"],
        "before":{"source_sha256":p["before_source_sha256"],"guest_sha256":p["before_guest_sha256"],"expected":ret,"observed":ret},
        "after":{"source_sha256":p["after_source_sha256"],"guest_sha256":p["after_guest_sha256"],"expected":ret,"observed":ret},
        "same_observed_outcome":true,"compliance":"NOT_VERIFIED","portable_attestation":false,
        "can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false});
    let mut r=json!({"comparison_request":cmp,"expected":{"case_id":"full-width","compiler_sha256":"f".repeat(64),
        "runtime":runtime,"before":ret,"after":ret},"observation":obs});pin_runtime(&mut r);r
}
#[test]
fn runtime_oracles_and_artifacts_are_bound_without_authority(){
    use atto_index::agent_scalar_rewrite::correlate_runtime;
    let r=runtime_fixture();let p=correlate_runtime(&r).unwrap();
    assert_eq!(p["state"],"DECLARED_RUNTIME_OBSERVATION_MATCH");
    assert_eq!(p["same_observed_outcome"],true);
    assert_eq!(p["semantic_equivalence_verified"],false);
    assert_eq!(p["execution_independently_verified"],false);
    for (key,val) in [("same_observed_outcome",json!(false)),("comparison_sha256",json!("a".repeat(64))),
        ("compiler_sha256",json!("a".repeat(64))),("portable_attestation",json!(true)),("can_apply_fixes",json!(true)),
        ("runtime",json!({})),("compliance",json!("PASS"))]{
        let mut b=r.clone();b["observation"][key]=val;pin_runtime(&mut b);
        assert!(correlate_runtime(&b).is_err(),"{key}");
    }
    for key in ["source_sha256","guest_sha256"]{
        let mut b=r.clone();b["observation"]["before"][key]=json!("a".repeat(64));pin_runtime(&mut b);
        assert!(correlate_runtime(&b).is_err(),"{key}");
    }
    for v in [json!("01"),json!("-0"),json!("9223372036854775808"),json!(4294967297u64)]{
        let mut b=r.clone();let bad=json!({"kind":"returned","value":v});
        b["expected"]["before"]=bad.clone();b["observation"]["before"]["expected"]=bad.clone();
        b["observation"]["before"]["observed"]=bad;pin_runtime(&mut b);
        assert!(correlate_runtime(&b).is_err());
    }
    let mut b=r.clone();b["observation"]["before"]["observed"]=json!({"kind":"returned","value":"1"});pin_runtime(&mut b);
    assert!(correlate_runtime(&b).is_err());
    assert_eq!(atto_index::agent_profile::discovery_tool("atto_index_agent_scalar_runtime",&r).unwrap().unwrap(),p);
    let out=std::process::Command::new(env!("CARGO_BIN_EXE_atto-index")).arg("agent-scalar-runtime").arg(r.to_string()).output().unwrap();
    assert!(out.status.success());assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(),p);
}
#[test]
fn differential_outcome_is_not_equivalence(){
    use atto_index::agent_scalar_rewrite::correlate_runtime;
    let mut r=runtime_fixture();
    let panic=json!({"kind":"panic","code":1});
    r["expected"]["after"]=panic.clone();r["observation"]["after"]["expected"]=panic.clone();
    r["observation"]["after"]["observed"]=panic;r["observation"]["same_observed_outcome"]=json!(false);
    pin_runtime(&mut r);assert!(correlate_runtime(&r).is_err()); // identical guest cannot disagree
    let cmp=&mut r["comparison_request"];
    cmp["receipt"]["after_guest_sha256"]=json!("e".repeat(64));cmp["receipt"]["guest_equal"]=json!(false);
    cmp["receipt"]["state"]=json!("DIFFERENT_PROJECTION_OR_GUEST");pin(cmp);
    let cmp_sha=r["comparison_request"]["expected"]["receipt_sha256"].clone();
    r["observation"]["comparison_sha256"]=cmp_sha;r["observation"]["after"]["guest_sha256"]=json!("e".repeat(64));
    pin_runtime(&mut r);
    let p=correlate_runtime(&r).unwrap();assert_eq!(p["same_observed_outcome"],false);
    assert_eq!(p["semantic_equivalence_verified"],false);
}
