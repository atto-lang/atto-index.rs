//! Compare independently counted producer facts, staged rollups and live SQL.
//! A partial projection only establishes parity for the records it emits.
use atto_index::{facts, ingest, parity, store::Store};
use std::collections::BTreeMap;
type Counts = BTreeMap<(String, String), i64>;

fn raw(stream: &str) -> Counts {
    let mut counts = Counts::new();
    let unit = facts::parse(stream).unwrap().path;
    for line in stream.lines().filter(|l| !l.trim().is_empty()) {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        let (kind, column) = match row["kind"].as_str().unwrap() {
            "call" => ("function", "callee"),
            "ref" => ("binding", "binding"),
            "field_ref" => ("field", "field"),
            _ => continue,
        };
        let target = row[column].as_str().unwrap();
        let key = if target.starts_with("builtin:") || target.contains("::") {
            target.to_owned()
        } else {
            format!("{unit}::{target}")
        };
        *counts.entry((kind.into(), key)).or_default() += 1;
    }
    counts
}

fn check(store: &Store, expected: &Counts) {
    for sql in [
        "SELECT kind,target,n FROM htap_ref_counts",
        "SELECT 'function',callee,count(*) FROM calls GROUP BY callee
        UNION ALL SELECT 'binding',binding,count(*) FROM refs GROUP BY binding
        UNION ALL SELECT 'field',field,count(*) FROM field_refs GROUP BY field",
    ] {
        let mut stmt = store.conn.prepare(sql).unwrap();
        let mut rows = stmt.query([]).unwrap();
        let mut actual = Counts::new();
        while let Some(row) = rows.next().unwrap() {
            assert!(actual
                .insert(
                    (row.get(0).unwrap(), row.get(1).unwrap()),
                    row.get(2).unwrap()
                )
                .is_none());
        }
        assert_eq!(&actual, expected);
    }
}

fn pair(source: &str, a: &str, b: &str, full: bool) {
    if full {
        assert_eq!(
            parity::compare_source_bound(a, b, source.as_bytes()).unwrap()
                ["source_bound_profile_match"],
            true
        );
    } else {
        assert_eq!(
            parity::compare_declarations(source.as_bytes(), a, b).unwrap()["equal"],
            true
        );
    }
    let expected = raw(a);
    assert_eq!(expected, raw(b));
    if full {
        assert!(!expected.is_empty());
    }
    for (first, second) in [(a, b), (b, a)] {
        let mut s = Store::open_memory().unwrap();
        s.conn
            .execute_batch("PRAGMA recursive_triggers=ON")
            .unwrap();
        let u = facts::parse(first).unwrap();
        let v = facts::parse(second).unwrap();
        assert_eq!(u.path, v.path);
        assert_ne!(u.compiler, v.compiler);
        ingest::replace_unit(&mut s, &u, Some(source), 0, 0).unwrap();
        let tx = s
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        tx.execute_batch(include_str!(
            "../schema/htap_reference_counts_experimental.sql"
        ))
        .unwrap();
        tx.commit().unwrap();
        check(&s, &expected);
        let before = s.generation().unwrap();
        s.conn
            .execute_batch(
                "CREATE TEMP TRIGGER fail_switch BEFORE UPDATE ON meta WHEN OLD.key='generation'
            BEGIN SELECT RAISE(ABORT,'injected switch failure'); END;",
            )
            .unwrap();
        assert!(ingest::replace_unit(&mut s, &v, Some(source), 0, 0).is_err());
        assert_eq!(s.generation().unwrap(), before);
        check(&s, &expected);
        s.conn.execute_batch("DROP TRIGGER fail_switch").unwrap();
        ingest::replace_unit(&mut s, &v, Some(source), 0, 0).unwrap();
        assert_eq!(s.generation().unwrap(), before + 1);
        assert_eq!(
            s.conn
                .query_row("SELECT compiler FROM units", [], |r| r.get::<_, String>(0))
                .unwrap(),
            v.compiler
        );
        check(&s, &expected);
        assert_eq!(s.remove_units(&[v.path]).unwrap(), 1);
        check(&s, &Counts::new());
    }
}

#[test]
fn historical_rust_java_counts_survive_producer_switch() {
    macro_rules! case {
        ($name:literal) => {
            pair(
                include_str!(concat!("parity/", $name, ".atto")),
                include_str!(concat!("parity/", $name, ".rs.jsonl")),
                include_str!(concat!("parity/", $name, ".java.jsonl")),
                true,
            )
        };
    }
    case!("pay");
    case!("bools");
    case!("chain");
    case!("nested");
    case!("reassign");
}

// Position-free partial exporters. Keep every emitted body field and duplicate.
// Producer-specific coverage gaps remain in the original streams. Declaration
// parity is checked separately and does not imply full body coverage.
fn emitted_rows(stream: &str) -> Vec<String> {
    let mut rows = Vec::new();
    for line in stream.lines() {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        match row["kind"].as_str().unwrap() {
            "unit" => assert_eq!(row["precision"], "none"),
            "function" => assert_eq!(row["coverage"], "partial"),
            _ => rows.push(row.to_string()),
        }
    }
    rows.sort_unstable();
    rows
}

// Captured via JS indexFactsV1, Forge index_facts::emit and Cranelift
// index_declarations_v1::emit on the four seven-producer triad.py inputs.
fn captures() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/htap_js_forge.json")).unwrap()
}

#[test]
fn js_forge_cranelift_projected_counts_survive_producer_switch() {
    let data = captures();
    let cases = data["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    for (case, (name, refs, calls, flows)) in cases.iter().zip([
        ("int_order", 2, 1, 3),
        ("main_arithmetic", 0, 0, 0),
        ("main_precedence", 0, 0, 0),
        ("scalar_chain", 3, 0, 2),
    ]) {
        assert_eq!(case["name"], name);
        let source = case["source"].as_str().unwrap();
        let streams = ["js", "forge", "cranelift"].map(|producer| {
            let stream = case[producer].as_str().unwrap();
            let unit = facts::parse(stream).unwrap();
            assert_eq!(unit.compiler, format!("atto-source.{producer}"));
            for (kind, n) in [("ref", refs), ("call", calls), ("flow", flows)] {
                assert_eq!(
                    unit.records.iter().filter(|r| r["kind"] == kind).count(),
                    n,
                    "{name}/{producer}/{kind}"
                );
            }
            stream
        });
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let (a, b) = (streams[i], streams[j]);
            assert_eq!(emitted_rows(a), emitted_rows(b), "{name}/{i}/{j}");
            assert_eq!(
                parity::compare_declarations(source.as_bytes(), a, b).unwrap()["full_fact_parity"],
                false
            );
            pair(source, a, b, false);
        }
    }
}

#[test]
fn matching_counts_do_not_hide_access_or_flow_changes() {
    let data = captures();
    let stream = data["cases"][0]["js"].as_str().unwrap();
    for (before, after) in [("read", "write"), ("DERIVED_FROM", "RETURNED_FROM")] {
        let changed = stream.replacen(&format!("\"{before}\""), &format!("\"{after}\""), 1);
        assert_eq!(raw(stream), raw(&changed));
        assert_ne!(emitted_rows(stream), emitted_rows(&changed));
    }
}
