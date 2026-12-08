use atto_index::facts;
use serde_json::{json, Value};

const RUST: &str = include_str!("fixtures/pay.jsonl");
const JAVA: &str = include_str!("parity/pay.java.jsonl");

fn rows(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|s| !s.trim().is_empty())
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn encode(records: &[Value]) -> String {
    records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
}

#[test]
fn invalid_source_coordinates_reject_entire_unit() {
    for fixture in [RUST, JAVA] {
        assert!(facts::parse(fixture).is_ok());
        let original = rows(fixture);
        for (index, row) in original.iter().enumerate() {
            for key in ["lines", "line", "col", "end_line"] {
                if row.get(key).is_none() {
                    continue;
                }
                for invalid in [json!(-1), json!(1.5), json!("1"), Value::Null, json!(u64::MAX)] {
                    let mut records = original.clone();
                    records[index][key] = invalid;
                    let err = facts::parse(&encode(&records)).unwrap_err();
                    assert!(err.contains(key), "{key} at record {index}: {err}");
                }
            }
        }
    }
}

#[test]
fn position_free_and_optional_coordinates_remain_accepted() {
    let java = facts::parse(JAVA).unwrap();
    assert!(java.records.iter().all(|row| row["line"] == json!(0)));
    let mut records = rows(RUST);
    for row in records.iter_mut().skip(1) {
        row.as_object_mut().unwrap().remove("col");
    }
    assert!(facts::parse(&encode(&records)).is_ok());
    records[1].as_object_mut().unwrap().remove("line");
    assert!(facts::parse(&encode(&records)).is_err());
}
