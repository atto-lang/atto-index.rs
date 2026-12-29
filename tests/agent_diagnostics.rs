use atto_index::agent_diagnostics::{inspect, inspect_json};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn request() -> Value {
    let source = "😀x\r\n";
    let expected = json!({"unit":"src/main.atto","source_sha256":format!("{:x}",Sha256::digest(source.as_bytes())),
        "compiler":"atto-source.rs","compiler_version":"0.2.0","compiler_git_sha":"a".repeat(40),"backend":"wasm","target":"wasm32-browser"});
    let mut report = expected.clone();
    report["schema"] = json!("atto-compiler-diagnostics-v1");
    report["outcome"] = json!("rejected");
    report["profile_compliance"] = json!("NOT_VERIFIED");
    report["diagnostics"] = json!([{"code":"E_TEST","severity":"error","message":"synthetic negative fixture",
        "position":{"line":1,"col":2},"precision":"compiler_reported_start","expected":null,"actual":null,"fixes":[],"rule":null}]);
    json!({"expected":expected,"source":source,"report":report})
}

#[test]
fn verifies_source_and_identity_without_certifying_producer() {
    let base = request();
    let report = inspect(&base).unwrap();
    assert_eq!(report["binding"],"DECLARED_SOURCE_MATCH");
    assert_eq!(report["compliance"],"NOT_VERIFIED");
    assert_eq!(report["producer_authenticated"],false);
    assert_eq!(report["can_apply_fixes"],false);
    assert_eq!(report["merge_eligible"],false);
    for key in base["expected"].as_object().unwrap().keys() {
        let mut bad = base.clone();
        bad["report"][key] = json!("wrong");
        assert!(inspect(&bad).is_err(),"{key}");
    }
    let mut bad = base.clone();
    bad["source"] = json!("different bytes");
    assert!(inspect(&bad).is_err());
    let mut accepted = base.clone();
    accepted["report"]["outcome"] = json!("accepted");
    accepted["report"]["diagnostics"] = json!([]);
    assert_eq!(inspect(&accepted).unwrap()["compliance"],"NOT_VERIFIED");
    assert!(inspect_json(r#"{"expected":{},"expected":{},"source":"","report":{}}"#).is_err());
}

#[test]
fn fail_closed_on_fake_fixes_rules_positions_and_success() {
    let base = request();
    for (key,value) in [
        ("rule",json!("strict_ownership")),("fixes",json!([{"replacement":"x"}])),
        ("expected",json!("int")),("actual",json!("string")),("severity",json!("warning")),
        ("position",json!({"line":1,"col":4})),("position",json!({"line":0,"col":1})),
        ("position",json!({"line":3,"col":1})),("precision",json!("unknown")),
    ] {
        let mut bad=base.clone();
        bad["report"]["diagnostics"][0][key]=value;
        assert!(inspect(&bad).is_err(),"{key}");
    }
    let mut bad=base.clone();
    bad["report"]["profile_compliance"]=json!("PASS");
    assert!(inspect(&bad).is_err());
    bad=base.clone();
    bad["report"]["diagnostics"]=json!([]);
    assert!(inspect(&bad).is_err());
    let mut unknown=base.clone();
    unknown["report"]["diagnostics"][0]["precision"]=json!("unknown");
    unknown["report"]["diagnostics"][0]["position"]=Value::Null;
    assert!(inspect(&unknown).is_ok());
}

#[test]
fn cli_and_mcp_dispatch_match_without_index() {
    let request=request();
    let expected=inspect(&request).unwrap();
    let output=std::process::Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .arg("agent-diagnostics").arg(request.to_string()).output().unwrap();
    assert!(output.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&output.stdout).unwrap(),expected);
    assert_eq!(atto_index::agent_profile::discovery_tool("atto_index_agent_diagnostics",&request).unwrap().unwrap(),expected);
}


#[test]
fn typed_v2_metadata_is_narrow_and_remains_unverified() {
    let mut r = request();
    r["report"]["schema"] = json!("atto-compiler-diagnostics-v2");
    let item = &mut r["report"]["diagnostics"][0];
    item["code"] = json!("E_TYPE");
    item["expected"] = json!("int");
    item["actual"] = json!("bool");
    let result = inspect(&r).unwrap();
    assert_eq!(result["compliance"], "NOT_VERIFIED");
    assert_eq!(result["rule_associations_authenticated"], false);
    assert_eq!(result["can_apply_fixes"], false);
    for (key, value) in [
        ("actual", Value::Null), ("actual", json!("int")),
        ("actual", json!("a\nb")), ("actual", json!("a".repeat(513))),
        ("rule", json!("strict_ownership")), ("code", json!("E_MOVED")),
    ] {
        let mut bad = r.clone();
        bad["report"]["diagnostics"][0][key] = value;
        assert!(inspect(&bad).is_err(), "{key}");
    }
    let mut v1 = r.clone();
    v1["report"]["schema"] = json!("atto-compiler-diagnostics-v1");
    assert!(inspect(&v1).is_err());
    let item = &mut r["report"]["diagnostics"][0];
    item["code"] = json!("E_MOVED");
    item["expected"] = Value::Null;
    item["actual"] = Value::Null;
    item["rule"] = json!("strict_ownership");
    assert_eq!(inspect(&r).unwrap()["diagnostics"][0]["rule"], "strict_ownership");
    r["report"]["diagnostics"][0]["rule"] = json!("checked_arithmetic");
    assert!(inspect(&r).is_err());
}
