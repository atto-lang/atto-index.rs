use atto_index::{facts, ingest::{apply_refresh, PreparedUnit}, mcp, store::Store};
use serde_json::{json, Value};

fn unit(name: &str) -> PreparedUnit {
    let unit = facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}.jsonl")).unwrap()).unwrap();
    let source = std::fs::read_to_string(format!("tests/fixtures/src/{name}.atto")).unwrap();
    PreparedUnit { size: source.len() as i64, mtime_ns: 1, unit, source }
}

#[test]
fn queries_answer_over_real_facts_and_rows_follow_their_unit() {
    let mut s = Store::open_memory().unwrap();
    apply_refresh(&mut s, 0, &[unit("pay"), unit("actors")], &[]).unwrap();
    let ask = |s: &Store, tool: &str, a: Value| mcp::call_tool(s, None, &format!("atto_index_{tool}"), &a).unwrap();

    let v = ask(&s, "search", json!({"query": "apply_discount(payable)"}));
    assert_eq!((v["matching_lines"].as_i64(), v["matches"][0]["in"].as_str()), (Some(1), Some("process")));
    assert_eq!(v["narrowed_by_index"], true);
    let v = ask(&s, "search", json!({"query": "discount", "mode": "symbol"}));
    assert_eq!(v["matches"][0]["symbol"], "apply_discount");
    let v = ask(&s, "search", json!({"query": "(int, int) -> int", "mode": "signature"}));
    assert_eq!(v["matches"][0]["symbol"], "charge");
    assert_eq!(ask(&s, "outline", json!({"path": "src/pay.atto"}))["outline"].as_array().unwrap().len(), 5);
    assert!(ask(&s, "map", json!({}))["shown"].as_u64().unwrap() > 0);
    let v = ask(&s, "relations", json!({"relation": "calls", "target": "process"}));
    assert_eq!((v["edges"][0]["from"].as_str(), v["edges"][0]["basis"].as_str()), (Some("charge/2"), Some("compiler")));
    let v = ask(&s, "relations", json!({"relation": "messages", "target": "int"}));
    assert!(v["edges"].as_array().unwrap().iter().any(|e| e["role"] == "sender"), "{v}");
    let v = ask(&s, "locate", json!({"text": "at src/pay.atto:15:3\nat src/pay.atto:26:13"}));
    assert_eq!(v["links"][0]["link"], "called_by_next", "{v}");
    let v = ask(&s, "brief", json!({"task": "add a coupon to the discount"}));
    assert_eq!(v["words_not_found"], json!(["coupon"]));
    let v = ask(&s, "what_if", json!({"target": "process", "change": "suspend"}));
    assert_eq!(v["must_change_total"], 2, "{v}");

    apply_refresh(&mut s, 1, &[], &["src/pay.atto".into()]).unwrap();
    assert_eq!(ask(&s, "search", json!({"query": "apply_discount"}))["matching_lines"], 0);
    assert!(ask(&s, "search", json!({"query": "discount", "mode": "symbol"}))["matches"].as_array().unwrap().is_empty());
}
