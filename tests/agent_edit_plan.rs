use atto_index::agent_edit_plan::{preview, preview_json};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn request() -> Value {
    let source = "😀bad\r\nend";
    let expected = json!({"unit":"src/main.atto","source_sha256":format!("{:x}",Sha256::digest(source.as_bytes())),
        "compiler":"atto-source.rs","compiler_version":"0.2.0","compiler_git_sha":"a".repeat(40),"backend":"wasm","target":"wasm32-browser"});
    let mut report = expected.clone();
    report["schema"] = json!("atto-compiler-diagnostics-v2");
    report["outcome"] = json!("rejected");
    report["profile_compliance"] = json!("NOT_VERIFIED");
    report["diagnostics"] = json!([{"code":"E_UNBOUND","severity":"error","message":"negative fixture",
        "position":{"line":1,"col":2},"precision":"compiler_reported_start","expected":null,"actual":null,"fixes":[],"rule":null}]);
    json!({"diagnostic":{"expected":expected,"source":source,"report":report},
        "edits":[{"start_byte":4,"end_byte":7,"expected_text":"bad","replacement":"good"}]})
}
#[test]
fn preview_order_and_transport() {
    let mut r=request();
    let p=preview(&r).unwrap();
    assert_eq!(p["proposed_source"],"😀good\r\nend");
    assert_eq!(p["proposed_sha256"],format!("{:x}",Sha256::digest("😀good\r\nend".as_bytes())));
    assert_eq!(p["can_apply_fixes"],false);
    assert_eq!(p["compliance"],"NOT_VERIFIED");
    r["edits"].as_array_mut().unwrap().push(json!({"start_byte":9,"end_byte":12,"expected_text":"end","replacement":"done"}));
    let a=preview(&r).unwrap();
    r["edits"].as_array_mut().unwrap().reverse();
    assert_eq!(a,preview(&r).unwrap());
    assert_eq!(a["proposed_source"],"😀good\r\ndone");
    assert_eq!(atto_index::agent_profile::discovery_tool("atto_index_agent_edit_preview",&r).unwrap().unwrap(),a);
    let out=std::process::Command::new(env!("CARGO_BIN_EXE_atto-index")).arg("agent-edit-preview").arg(r.to_string()).output().unwrap();
    assert!(out.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(),a);
}
#[test]
fn rejects_invalid_edits_and_stale_source() {
    let r=request();
    for (key,value) in [
        ("start_byte",json!(1)),("end_byte",json!(8)),("start_byte",json!(8)),
        ("end_byte",json!(999)),("start_byte",json!(-1)),("expected_text",json!("old")),
        ("replacement",json!("bad")),("replacement",json!("\u0000")),("replacement",json!("x".repeat(65536)))
    ] {
        let mut b=r.clone();b["edits"][0][key]=value;
        assert!(preview(&b).is_err(),"{key}");
    }
    for extra in [
        json!({"start_byte":4,"end_byte":4,"expected_text":"","replacement":"x"}),
        json!({"start_byte":5,"end_byte":7,"expected_text":"ad","replacement":"x"}),
        json!({"start_byte":7,"end_byte":7,"expected_text":"","replacement":"x"})
    ] {
        let mut b=r.clone();b["edits"].as_array_mut().unwrap().push(extra);
        assert!(preview(&b).is_err());
    }
    let mut b=r.clone();b["diagnostic"]["source"]=json!("changed");
    assert!(preview(&b).is_err());
    let mut b=r.clone();b["diagnostic"]["report"]["outcome"]=json!("accepted");
    b["diagnostic"]["report"]["diagnostics"]=json!([]);
    assert!(preview(&b).is_err());
    assert!(preview_json(r#"{"diagnostic":{},"edits":[],"edits":[]}"#).is_err());
}


fn recheck_request() -> Value {
    let proposal = request();
    let p = preview(&proposal).unwrap();
    let before = proposal["diagnostic"]["report"].clone();
    let mut after = before.clone();
    after["source_sha256"] = p["proposed_sha256"].clone();
    after["outcome"] = json!("accepted");
    after["diagnostics"] = json!([]);
    json!({"preview_request":proposal,"expected_plan_sha256":p["plan_sha256"],
        "receipt":{"schema":"atto-compiler-repair-recheck-v1","mode":"closed-browser-posix-v1",
            "plan_sha256":p["plan_sha256"],"before":before,"after":after,"profile_compliance":"NOT_VERIFIED"}})
}

#[test]
fn recheck_binds_exact_replayed_rejection_and_after_identity() {
    use atto_index::agent_edit_plan::recheck;
    let base = recheck_request();
    let result = recheck(&base).unwrap();
    assert_eq!(result["state"],"DECLARED_ACCEPTED");
    for key in ["producer_authenticated","execution_independently_verified","can_apply_fixes","can_skip_tests","merge_eligible"] {
        assert_eq!(result[key],false,"{key}");
    }
    assert_eq!(result["compliance"],"NOT_VERIFIED");
    for key in ["unit","source_sha256","compiler","compiler_version","compiler_git_sha","backend","target","schema","profile_compliance"] {
        let mut bad=base.clone();bad["receipt"]["after"][key]=json!("wrong");
        assert!(recheck(&bad).is_err(),"{key}");
    }
    for key in ["plan_sha256","mode","schema","profile_compliance"] {
        let mut bad=base.clone();bad["receipt"][key]=json!("wrong");
        assert!(recheck(&bad).is_err(),"{key}");
    }
    let mut bad=base.clone();
    bad["receipt"]["before"]["diagnostics"][0]["message"]=json!("different replay");
    assert!(recheck(&bad).is_err());
    let mut bad=base.clone();
    bad["expected_plan_sha256"]=json!("0".repeat(64));
    assert!(recheck(&bad).is_err());
    let mut bad=base.clone();
    bad["preview_request"]["edits"][0]["replacement"]=json!("other");
    assert!(recheck(&bad).is_err());
    let mut bad=base.clone();
    bad["receipt"]["verified"]=json!(true);
    assert!(recheck(&bad).is_err());
    assert_eq!(atto_index::agent_profile::discovery_tool("atto_index_agent_edit_recheck",&base).unwrap().unwrap(),result);
    let out=std::process::Command::new(env!("CARGO_BIN_EXE_atto-index")).arg("agent-edit-recheck").arg(base.to_string()).output().unwrap();
    assert!(out.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(),result);
}

#[test]
fn rejected_candidate_retains_diagnostic_and_does_not_authorize() {
    let mut r=recheck_request();
    let mut after=r["receipt"]["before"].clone();
    after["source_sha256"]=r["receipt"]["after"]["source_sha256"].clone();
    r["receipt"]["after"]=after;
    let result=atto_index::agent_edit_plan::recheck(&r).unwrap();
    assert_eq!(result["state"],"DECLARED_REJECTED");
    assert_eq!(result["diagnostics"][0]["code"],"E_UNBOUND");
    assert_eq!(result["can_apply_fixes"],false);
    assert!(atto_index::agent_edit_plan::recheck_json(r#"{"receipt":{},"receipt":{},"preview_request":{},"expected_plan_sha256":""}"#).is_err());
}
