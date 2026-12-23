use atto_index::{facts, ingest::replace_unit, store::Store};
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("fixtures/pay.jsonl");

fn stream(rows: &[Value]) -> String {
    rows.iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn semantic_fields_cannot_default_during_read_or_publication() {
    let rows: Vec<Value> = FIXTURE
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let original = facts::parse(FIXTURE).unwrap();
    let mut store = Store::open_memory().unwrap();
    replace_unit(&mut store, &original, None, 0, 0).unwrap();
    let generation = store.generation().unwrap();
    for (kind, field, wrong) in [
        (
            "function",
            "ret",
            vec![json!(null), json!(false), json!(""), json!(" ")],
        ),
        (
            "function",
            "suspends",
            vec![json!(null), json!(0), json!("false")],
        ),
        (
            "binding",
            "type",
            vec![json!(null), json!(false), json!(""), json!(" ")],
        ),
        (
            "binding",
            "mutable",
            vec![json!(null), json!(0), json!("false")],
        ),
    ] {
        let idx = rows.iter().position(|r| r["kind"] == kind).unwrap();
        for value in std::iter::once(None).chain(wrong.into_iter().map(Some)) {
            let mut changed = rows.clone();
            let record = changed[idx].as_object_mut().unwrap();
            match value {
                Some(v) => {
                    record.insert(field.into(), v);
                }
                None => {
                    record.remove(field);
                }
            }
            assert!(facts::parse(&stream(&changed)).is_err(), "{kind}/{field}");
            // Unit fields are public; exercise publication independently of parse.
            let mut direct = original.clone();
            direct.compiler_version.push_str("-changed");
            direct.records = changed[1..].to_vec();
            assert!(
                replace_unit(&mut store, &direct, None, 0, 0).is_err(),
                "{kind}/{field}"
            );
            assert_eq!(store.generation().unwrap(), generation);
            let version: String = store
                .conn
                .query_row(
                    "SELECT compiler_version FROM units WHERE path=?1",
                    [&original.path],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(version, original.compiler_version);
        }
    }
}

#[test]
fn explicit_booleans_and_unknown_positions_are_accepted() {
    let mut rows: Vec<Value> = FIXTURE
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    rows[0]["precision"] = json!("none");
    for record in rows.iter_mut().skip(1) {
        record["line"] = json!(0);
        record["col"] = json!(0);
        match record["kind"].as_str() {
            Some("function") => {
                record["end_line"] = json!(0);
                record["suspends"] = json!(true);
            }
            Some("binding") => record["mutable"] = json!(true),
            _ => {}
        }
    }
    assert!(facts::parse(&stream(&rows)).is_ok());
    assert!(facts::parse(include_str!("fixtures/rejected.jsonl")).is_ok());
}
