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
