//! Cross-compiler parity: atto-source.rs (`attoc --index`) and
//! atto-source.java (`--index-facts-v1`) must emit identical position-free
//! facts for the same source. tests/parity/<case>.{atto,rs.jsonl,java.jsonl}
//! are real compiler outputs; regenerate them with tests/parity/regen.sh.

use std::path::Path;

fn read(n: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/parity")
            .join(n),
    )
    .unwrap()
}

const CASES: &[&str] = &["bools", "chain", "nested", "pay", "reassign"];

#[test]
fn rs_and_java_facts_are_identical_position_free() {
    let mut facts = 0;
    for c in CASES {
        let v = atto_index::parity::compare(
            &read(&format!("{c}.rs.jsonl")),
            &read(&format!("{c}.java.jsonl")),
        )
        .unwrap();
        assert_eq!(v["equal"], true, "{c}: {v:#}");
        facts += v["by_kind"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["matched"].as_i64().unwrap())
            .sum::<i64>();
    }
    assert!(facts >= 264, "corpus shrank: {facts}");
}

#[test]
fn parity_detects_a_single_differing_fact() {
    let rs = read("nested.rs.jsonl");
    let java = read("nested.java.jsonl").replacen(
        "\"rel\":\"COPIED_FROM\"",
        "\"rel\":\"DERIVED_FROM\"",
        1,
    );
    let v = atto_index::parity::compare(&rs, &java).unwrap();
    assert_eq!(v["equal"], false);
    assert_eq!(v["only_left"].as_array().unwrap().len(), 1);
    assert_eq!(v["only_right"].as_array().unwrap().len(), 1);
    // different source bytes are never "equal"
    let other = read("chain.java.jsonl");
    assert_eq!(
        atto_index::parity::compare(&rs, &other).unwrap()["equal"],
        false
    );
}
