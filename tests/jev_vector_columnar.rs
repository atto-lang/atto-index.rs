//! End-to-end: ingest a fixture, then exercise vector similarity and the
//! columnar export/scan round-trip through the public library API.

use atto_index::store::Store;

fn ingest_pay(store: &mut Store) {
    let facts = std::fs::read_to_string("tests/fixtures/pay.jsonl").unwrap();
    let unit = atto_index::facts::parse(&facts).unwrap();
    let source = std::fs::read_to_string("tests/fixtures/src/pay.atto").unwrap();
    atto_index::ingest::replace_unit(store, &unit, Some(&source), source.len() as i64, 0).unwrap();
}

#[test]
fn vectors_are_populated_by_ingest_and_similar_finds_functions() {
    let mut store = Store::open_memory().unwrap();
    ingest_pay(&mut store);
    let n: i64 = store
        .conn
        .query_row("SELECT count(*) FROM vectors", [], |r| r.get(0))
        .unwrap();
    assert!(n > 0, "ingest must embed function signatures");
    let v = atto_index::vector::similar(&store.conn, "payable", 10).unwrap();
    assert!(!v["results"].as_array().unwrap().is_empty());
    assert!(v["dim"].as_u64().unwrap() >= 8);
    // Empty query is rejected, not silently scored.
    assert!(atto_index::vector::similar(&store.conn, "  ", 10).is_err());
}

#[test]
fn columnar_export_roundtrips_through_scan() {
    let mut store = Store::open_memory().unwrap();
    ingest_pay(&mut store);
    let bytes = atto_index::columnar::export_table(&store.conn, "calls").unwrap();
    let file = atto_index::columnar::ColumnarFile::parse(&bytes).unwrap();
    let rows = file.scan(None, None).unwrap();
    let expected: i64 = store
        .conn
        .query_row("SELECT count(*) FROM calls", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows.len() as i64, expected);
    // Projection keeps only requested columns.
    let projected = file.scan(None, Some(&["callee"])).unwrap();
    assert!(projected.iter().all(|r| r.as_object().unwrap().len() == 1));
    // Non-allowlisted tables are refused.
    assert!(atto_index::columnar::export_table(&store.conn, "units").is_err());
}

#[test]
fn jev_fusion_ranks_vector_signal_above_lexical_only() {
    use atto_index::jev::*;
    let scope = Scope {
        workspace: [1; 32],
        snapshot: [2; 32],
        predicate: [3; 32],
        provider_profile: [4; 32],
    };
    let a = Candidate {
        key: "a".into(),
        workspace: scope.workspace,
        snapshot: scope.snapshot,
        input: [5; 32],
        lexical_rank: Some(1),
        vector_rank: None,
        ontology_rank: None,
        decision: None,
    };
    let b = Candidate {
        key: "b".into(),
        workspace: scope.workspace,
        snapshot: scope.snapshot,
        input: [5; 32],
        lexical_rank: Some(2),
        vector_rank: Some(1),
        ontology_rank: None,
        decision: None,
    };
    let ranked = rank(&scope, vec![a, b], 2, false).unwrap();
    assert_eq!(ranked[0].candidate.key, "b");
}
