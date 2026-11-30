use atto_index::facts;
use serde_json::Value;

#[test]
fn negative_source_line_rejects_entire_unit() {
    let text = include_str!("fixtures/pay.jsonl");
    let mut records: Vec<Value> = text.lines().filter(|s| !s.trim().is_empty())
        .map(|s| serde_json::from_str(s).unwrap()).collect();
    assert!(records.len() > 1);
    assert!(facts::parse(text).is_ok());
    records[1]["line"] = (-1).into();
    let invalid = records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    assert!(facts::parse(&invalid).is_err());
}
