//! Constants, built-ins and functions that are used as values, from facts that
//! atto-source.cranelift wrote for `fixtures/function_values/values.atto`.
use atto_index::{facts, ingest::replace_unit, query::Index, store::Store};
use serde_json::Value;

const SOURCE: &str = include_str!("fixtures/function_values/values.atto");
const FACTS: &str = include_str!("fixtures/function_values/values.jsonl");

fn store() -> Store {
    let mut store = Store::open_memory().unwrap();
    let unit = facts::parse(FACTS).unwrap();
    replace_unit(&mut store, &unit, Some(SOURCE), SOURCE.len() as i64, 0).unwrap();
    store
}
/// `line access` of each reference, sorted.
fn references(index: &Index, name: &str) -> Vec<String> {
    let found = index.references(name, 20).unwrap();
    let rows = found["references"].as_array().unwrap().iter();
    let mut rows: Vec<_> = rows
        .map(|row| format!("{} {}", row["line"], row["access"].as_str().unwrap()))
        .collect();
    rows.sort();
    rows
}

#[test]
fn a_function_value_is_a_reference_but_no_call() {
    let store = store();
    let index = Index::new(&store.conn);
    assert_eq!(references(&index, "twice"), ["7 call", "7 value"]);
    let effects = index.effects("main", 4).unwrap();
    let unknown = effects["unknown"].as_array().unwrap();
    assert!(
        unknown.iter().any(|row| row["unresolved_callee"] == "values.atto::twice/1"),
        "{effects}"
    );
    assert_eq!(effects["direct"][0]["effect"], "io.write:stdio.println");
}

#[test]
fn a_constant_is_a_field_without_an_owner() {
    let store = store();
    let index = Index::new(&store.conn);
    assert_eq!(references(&index, "STEP"), ["2 read", "5 read"]);
    let node: Value = index.node("values.atto::field:STEP").unwrap();
    assert_eq!((&node["kind"], &node["name"]), (&"field".into(), &"STEP".into()));
}
