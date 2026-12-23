use atto_index::parity::{compare, compare_declarations};
use serde_json::Value;

const SOURCE: &[u8] = include_bytes!("parity/chain.atto");
const RUST: &str = include_str!("parity/chain.rs.jsonl");
const JAVA: &str = include_str!("parity/chain.java.jsonl");

fn partial() -> String {
    let mut lines = Vec::new();
    for line in RUST.lines() {
        let mut v: Value = serde_json::from_str(line).unwrap();
        match v["kind"].as_str().unwrap() {
            "unit" => v["compiler"] = "atto-source.llvm".into(),
            "function" => {
                v["coverage"] = "partial".into();
                v["gaps"] = serde_json::json!(["body-not-exported"]);
            }
            "binding" if v["role"] == "param" => {}
            _ => continue,
        }
        lines.push(v.to_string());
    }
    lines.join("\n")
}

#[test]
fn partial_declarations_are_not_full_parity() {
    let llvm = partial();
    for other in [RUST, JAVA] {
        let result = compare_declarations(SOURCE, other, &llvm).unwrap();
        assert_eq!(result["equal"], true);
        assert_eq!(result["full_fact_parity"], false);
        assert_eq!(result["left_functions"], 4);
        assert_eq!(compare(other, &llvm).unwrap()["equal"], false);
    }
}

#[test]
fn source_and_distinct_producers_are_required() {
    assert!(compare_declarations(b"different", RUST, &partial()).is_err());
    assert!(compare_declarations(SOURCE, RUST, RUST).is_err());
}

#[test]
fn missing_duplicate_or_changed_parameters_are_detected() {
    let llvm = partial();
    let param = llvm
        .lines()
        .find(|l| l.contains("normalize/1#raw@0"))
        .unwrap();
    let missing = llvm
        .lines()
        .filter(|l| *l != param)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(compare_declarations(SOURCE, RUST, &missing).is_err());
    let duplicate = format!("{llvm}\n{param}");
    assert!(compare_declarations(SOURCE, RUST, &duplicate).is_err());
    let changed = llvm.replacen("\"type\":\"int\"", "\"type\":\"bool\"", 1);
    let result = compare_declarations(SOURCE, RUST, &changed).unwrap();
    assert_eq!(result["equal"], false);
    assert_eq!(
        result["differing_functions"],
        serde_json::json!(["normalize/1"])
    );
}
