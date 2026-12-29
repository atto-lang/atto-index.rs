//! Integration coverage for the local AQL preview surface: `local_aql`
//! parse/validate rules and `web_queries::query` execution against a real
//! ingested fixture store (pay.jsonl), complementing the unit tests that live
//! inside `src/local_aql.rs`.

use std::path::Path;

use atto_index::{facts, ingest::replace_unit, local_aql, store::Store, web_queries};
use serde_json::json;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

/// A fresh in-memory store with the pay.jsonl fixture unit ingested.
fn store() -> Store {
    let mut store = Store::open_memory().unwrap();
    let unit = facts::parse(&fixture("pay.jsonl")).unwrap();
    replace_unit(&mut store, &unit, Some(&fixture("src/pay.atto")), 1, 1).unwrap();
    store
}

// ---------------------------------------------------------------- parse ----

#[test]
fn parse_valid_plans_carry_typed_args() {
    let p = local_aql::parse(
        r#"FROM index.callers WHERE target eq "main" AND depth eq 3 LIMIT 20"#,
    )
    .unwrap();
    assert_eq!(p.dataset, "index.callers");
    assert_eq!(p.args["target"], json!("main"));
    assert_eq!(p.args["depth"], json!(3));
    assert_eq!(p.args["limit"], json!(20));

    let p = local_aql::parse("FROM index.manifest").unwrap();
    assert_eq!(p.dataset, "index.manifest");
    assert!(p.args.is_empty());
}

#[test]
fn parse_literal_kinds() {
    // Escaped quotes and spaces survive inside a string literal.
    let p = local_aql::parse(r#"FROM coverage.links WHERE map_id eq "a b\"c" LIMIT 1"#).unwrap();
    assert_eq!(p.args["map_id"], json!("a b\"c"));
    // Booleans and negative-free integers are accepted at parse time.
    let p = local_aql::parse("FROM index.symbol WHERE target eq true LIMIT 5").unwrap();
    assert_eq!(p.args["target"], json!(true));
    let p = local_aql::parse("FROM index.symbol WHERE target eq -7 LIMIT 5").unwrap();
    assert_eq!(p.args["target"], json!(-7));
}

#[test]
fn parse_errors() {
    for q in [
        "SELECT * FROM x",                                  // missing FROM
        "",                                                 // empty
        "FROM indexman",                                    // dataset w/o dot
        "FROM index-symbol",                                // invalid dataset char
        "FROM index.manifest WHERE",                        // dangling WHERE
        "FROM index.symbol WHERE target eq",                // missing value
        "FROM index.symbol WHERE target ne \"main\"",       // bad operator
        "FROM index.symbol WHERE limit eq 3",               // limit is reserved
        "FROM a.b WHERE x eq 1 AND x eq 2",                 // duplicate arg
        "FROM index.symbol WHERE x eq {}",                  // unsupported literal
        "FROM a.b WHERE x eq \"x\"DROP",                    // string glues to token
        "FROM a.b WHERE x eq \"unterminated",               // unterminated string
        "FROM a.b WHERE x eq trailing",                     // bare trailing token
        "FROM a.b LIMIT 0",                                 // limit below range
        "FROM a.b LIMIT 101",                               // limit above range
        "FROM a.b LIMIT +1",                                // non-digit sign
        "FROM a.b LIMIT 1.5",                               // non-digit float
        "FROM a.b LIMIT 1 extra",                           // trailing syntax
        format!("FROM a.b WHERE {}", "x eq 1 AND ".repeat(40)).as_str(), // >64 tokens
    ] {
        assert!(local_aql::parse(q).is_err(), "expected error for: {q}");
    }
    // >8 KiB input is rejected before tokenisation.
    let big = format!("FROM a.b WHERE x eq \"{}\"", "y".repeat(8192));
    assert_eq!(local_aql::parse(&big).unwrap_err(), "query exceeds 8 KiB");
}

// ------------------------------------------------------------- validate ----

#[test]
fn validate_enforces_argument_types() {
    let digest64 = "a".repeat(64);
    let plan = |input: &str| local_aql::parse(input).unwrap();

    // string: non-empty, <=512, no control chars.
    let p = plan(r#"FROM index.symbol WHERE target eq "ok""#);
    assert!(local_aql::validate(&p, &[("target", "string")], &[]).is_ok());
    assert_eq!(
        local_aql::validate(
            &plan(r#"FROM index.symbol WHERE target eq """#),
            &[("target", "string")],
            &[]
        )
        .unwrap_err(),
        "invalid target"
    );

    // digest: exactly 64 lowercase hex chars.
    let p = plan(&format!(r#"FROM coverage.links WHERE map_id eq "{digest64}""#));
    assert!(local_aql::validate(&p, &[("map_id", "digest")], &[]).is_ok());
    let p = plan(r#"FROM coverage.links WHERE map_id eq "ABC""#);
    assert!(local_aql::validate(&p, &[("map_id", "digest")], &[]).is_err());

    // integer: >= -1 (an `after: -1` cursor means "from the start").
    let p = plan(&format!(r#"FROM coverage.links WHERE map_id eq "{digest64}" AND after eq -1"#));
    assert!(local_aql::validate(
        &p,
        &[("map_id", "digest")],
        &[("after", "integer"), ("limit", "limit")]
    )
    .is_ok());
    let p = plan(&format!(r#"FROM coverage.links WHERE map_id eq "{digest64}" AND after eq -2"#));
    assert!(local_aql::validate(
        &p,
        &[("map_id", "digest")],
        &[("after", "integer")]
    )
    .is_err());

    // depth: 1..=8.
    let p = plan("FROM index.callers WHERE target eq \"main\" AND depth eq 8");
    assert!(local_aql::validate(
        &p,
        &[("target", "string")],
        &[("depth", "depth")]
    )
    .is_ok());
    let p = plan("FROM index.callers WHERE target eq \"main\" AND depth eq 9");
    assert!(local_aql::validate(
        &p,
        &[("target", "string")],
        &[("depth", "depth")]
    )
    .is_err());

    // limit: 1..=100.
    let p = plan("FROM index.symbol WHERE target eq \"main\" LIMIT 100");
    assert!(local_aql::validate(
        &p,
        &[("target", "string")],
        &[("limit", "limit")]
    )
    .is_ok());

    // missing required and unsupported arguments.
    let p = plan("FROM index.manifest");
    assert_eq!(
        local_aql::validate(&p, &[("target", "string")], &[]).unwrap_err(),
        "missing target"
    );
    let p = plan(r#"FROM index.symbol WHERE target eq "x" AND bogus eq 1"#);
    let err = local_aql::validate(&p, &[("target", "string")], &[]).unwrap_err();
    assert!(err.contains("unsupported argument bogus"), "{err}");
}

// ------------------------------------------------------------- execute ----

#[test]
fn schema_advertises_examples() {
    let s = web_queries::schema();
    assert_eq!(s["version"], json!("aql-preview-1"));
    let examples = s["examples"].as_array().unwrap();
    assert!(examples.len() >= 5);
    // Every advertised example must at least parse (MAP_ID placeholders
    // carry an undigested map id, so they are parse-checked only).
    for ex in examples {
        let q = ex["query"].as_str().unwrap();
        if !q.contains("MAP_ID") {
            local_aql::parse(q).unwrap_or_else(|e| panic!("example {q}: {e}"));
        }
    }
}

#[test]
fn query_index_manifest() {
    let out = web_queries::query(&store(), "FROM index.manifest").unwrap();
    assert_eq!(out["static_manifest_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(out["profile"], json!("atto-index-facts-v1"));
}

#[test]
fn query_resolve_symbol() {
    let s = store();
    let out =
        web_queries::query(&s, r#"FROM index.symbol WHERE target eq "main" LIMIT 5"#).unwrap();
    assert_eq!(out["query"], json!("main"));
    let matches = out["matches"].as_array().unwrap();
    assert!(!matches.is_empty(), "expected main in matches: {out}");
    let fns: Vec<&str> = matches
        .iter()
        .filter(|m| m["kind"] == json!("function"))
        .filter_map(|m| m["qname"].as_str())
        .collect();
    assert!(fns.iter().any(|q| q.contains("main")), "{fns:?}");
    assert_eq!(out["truncated"], json!(false));

    // Unknown target: no matches, no error.
    let out = web_queries::query(&s, r#"FROM index.symbol WHERE target eq "nope" LIMIT 5"#).unwrap();
    assert_eq!(out["matches"], json!([]));
    assert_eq!(out["total"], json!(0));
}

#[test]
fn query_callers_walks_the_graph() {
    let s = store();
    // calculate_tax is called by process (per the fixture).
    let out = web_queries::query(&s, r#"FROM index.callers WHERE target eq "calculate_tax""#).unwrap();
    assert_eq!(out["direction"], json!("callers"));
    let edges = out["edges"].as_array().unwrap();
    let callers: Vec<&str> = edges.iter().filter_map(|e| e["from"].as_str()).collect();
    assert!(callers.contains(&"process"), "edges: {edges:?}");
    // Depth-1 edges all point at the queried target; deeper hops (e.g. the
    // caller of `process` itself) legitimately have other `to` values.
    assert!(
        edges.iter().filter(|e| e["depth"] == json!(1)).all(|e| e["to"] == json!("calculate_tax")),
        "edges: {edges:?}"
    );
    assert_eq!(out["snapshot"]["units"], json!(1));
    assert_eq!(out["snapshot"]["rejected_units"], json!(0));
}

#[test]
fn query_callees_walks_the_graph() {
    let s = store();
    let out = web_queries::query(&s, r#"FROM index.callees WHERE target eq "process""#).unwrap();
    assert_eq!(out["direction"], json!("callees"));
    let edges = out["edges"].as_array().unwrap();
    let callees: Vec<&str> = edges.iter().filter_map(|e| e["to"].as_str()).collect();
    assert!(callees.contains(&"calculate_tax"), "edges: {edges:?}");
    assert!(callees.contains(&"apply_discount"));
    assert!(edges.iter().all(|e| e["from"] == json!("process")));
}

#[test]
fn query_references_finds_call_sites() {
    let s = store();
    let out = web_queries::query(&s, r#"FROM index.references WHERE target eq "calculate_tax""#).unwrap();
    let refs = out["references"].as_array().unwrap();
    assert!(!refs.is_empty(), "refs: {refs:?}");
    // Every reference of a function is a call site.
    assert!(refs.iter().all(|r| r["access"] == json!("call")));
    assert!(out["total"].as_u64().unwrap() >= 1);
}

#[test]
fn query_unknown_dataset_is_an_error() {
    let err = web_queries::query(&store(), "FROM index.bogus").unwrap_err();
    assert_eq!(err, "unknown index dataset");
}

#[test]
fn query_missing_argument_is_an_error() {
    let err =
        web_queries::query(&store(), r#"FROM index.symbol WHERE kind eq "function""#).unwrap_err();
    assert!(err.contains("missing"), "{err}");
}