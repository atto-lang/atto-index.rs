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
        // A matching claimed digest is insufficient: bind both streams to
        // the actual fixture bytes and require distinct producer identities.
        let source = read(&format!("{c}.atto"));
        let rs = atto_index::facts::parse(&read(&format!("{c}.rs.jsonl"))).unwrap();
        let java = atto_index::facts::parse(&read(&format!("{c}.java.jsonl"))).unwrap();
        let expected = atto_index::update::hex_sha256(source.as_bytes());
        assert_eq!(rs.sha256, expected, "{c}: Rust source digest mismatch");
        assert_eq!(java.sha256, expected, "{c}: Java source digest mismatch");
        assert_eq!(rs.compiler, "atto-source.rs");
        assert_eq!(java.compiler, "atto-source.java");
        assert_eq!(rs.outcome, "accepted");
        assert_eq!(java.outcome, "accepted");
        for unit in [&rs, &java] {
            let functions: Vec<_> = unit
                .records
                .iter()
                .filter(|r| r["kind"] == "function")
                .collect();
            assert!(!functions.is_empty(), "{c}: empty function inventory");
            assert!(
                functions
                    .iter()
                    .all(|r| r["coverage"] == "full"
                        && r["gaps"].as_array().is_some_and(Vec::is_empty)),
                "{c}: incomplete fixture is not full-profile evidence"
            );
        }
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

#[test]
fn source_bound_parity_rejects_vacuous_or_unbound_matches(){
    use atto_index::parity::compare_source_bound;
    let l=read("pay.rs.jsonl");let r=read("pay.java.jsonl");let src=read("pay.atto");
    let v=compare_source_bound(&l,&r,src.as_bytes()).unwrap();
    assert_eq!(v["source_bound_profile_match"],true);
    assert_eq!(compare_source_bound(&l,&l,src.as_bytes()).unwrap()["source_bound_profile_match"],false);
    assert_eq!(compare_source_bound(&l,&r,b"not the source").unwrap()["source_bound_profile_match"],false);
    let empty_l=l.lines().next().unwrap();let empty_r=r.lines().next().unwrap();
    let v=compare_source_bound(empty_l,empty_r,src.as_bytes()).unwrap();
    assert_eq!(v["equal"],true);assert_eq!(v["source_bound_profile_match"],false);
    let partial=|s:&str|s.lines().map(|line|{
        let mut v:serde_json::Value=serde_json::from_str(line).unwrap();
        if v["kind"]=="function"{v["coverage"]=serde_json::json!("partial");}
        v.to_string()
    }).collect::<Vec<_>>().join("\n");
    assert_eq!(compare_source_bound(&partial(&l),&partial(&r),src.as_bytes()).unwrap()["source_bound_profile_match"],false);
}
