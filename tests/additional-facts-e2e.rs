//! Additional facts-ingest tests: canonical path rules, fixture parsing,
//! and idempotent re-ingest of the same unit into an in-memory store.
use atto_index::facts;
use atto_index::ingest::replace_unit;
use atto_index::store::Store;
use std::path::Path;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

#[test]
fn unit_path_rules_reject_traversal_and_aliasing() {
    for bad in [
        "",
        "/abs.atto",
        "../escape.atto",
        "a//b.atto",
        "a/./b.atto",
        "a\\b.atto",
        "C:/x.atto",
    ] {
        assert!(
            facts::validate_unit_path(bad).is_err(),
            "{bad:?} must be rejected"
        );
    }
    for good in ["src/main.atto", "main.atto", "a/b/c.atto"] {
        assert!(facts::validate_unit_path(good).is_ok(), "{good:?}");
    }
}

#[test]
fn fixture_parses_and_reingest_is_idempotent() {
    let unit = facts::parse(&fixture("actors.jsonl")).unwrap();
    assert_eq!(unit.path, "src/actors.atto");
    assert!(unit
        .records
        .iter()
        .any(|r| r.get("kind").and_then(|k| k.as_str()) == Some("function")));
    let mut store = Store::open_memory().unwrap();
    let first = replace_unit(&mut store, &unit, None, 1, 1).unwrap();
    assert!(first.rows > 0);
    let second = replace_unit(&mut store, &unit, None, 1, 1).unwrap();
    assert_eq!(second.rows, 0, "identical re-ingest must write no rows");
    assert_eq!(second.generation, first.generation);
    let inventory = store.unit_inventory().unwrap();
    assert!(inventory.iter().any(|u| u.0 == "src/actors.atto"));
}

#[test]
fn malformed_facts_fail_closed() {
    assert!(facts::parse("not json\n").is_err());
    assert!(facts::parse("{\"kind\":\"unit\",\"schema\":\"wrong\"}\n").is_err());
    assert!(facts::parse("").is_err());
}
