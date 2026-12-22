//! Release acceptance tests (see docs/ACCEPTANCE.md). Fixtures under
//! tests/fixtures are real `attoc --index` output (atto-source.rs), so these
//! run offline and without a compiler.

use std::path::Path;

use atto_index::facts;
use atto_index::ingest::replace_unit;
use atto_index::query::Index;
use atto_index::store::Store;
use serde_json::Value;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

fn ingest(store: &mut Store, facts_file: &str, source_file: &str) {
    let unit = facts::parse(&fixture(facts_file)).unwrap();
    replace_unit(store, &unit, Some(&fixture(source_file)), 1, 1).unwrap();
}

/// Every fact row, normalized: no unit ids, no generations, sorted.
fn normalized(store: &Store) -> Vec<String> {
    let mut out = Vec::new();
    for (t, cols) in [
        (
            "functions",
            "key,qname,arity,owner,ret,suspends,line,col,end_line,coverage,gaps,rejected",
        ),
        (
            "bindings",
            "key,fn,name,type,mutable,role,param_index,line,col",
        ),
        ("refs", "binding,fn,access,line,col,guard"),
        ("field_refs", "field,fn,access,line,col,guard"),
        ("calls", "fn,callee,call_kind,certainty,line,col,guard,args"),
        ("flows", "fn,dst,src,rel,line,col,guard"),
        (
            "guards",
            "key,fn,parent,form,arm,line,col,text,reads,negates",
        ),
        ("sites", "fn,line,col,guard"),
    ] {
        let sql = format!("SELECT {cols} FROM {t}");
        let mut st = store.conn.prepare(&sql).unwrap();
        let n = st.column_count();
        let rows = st
            .query_map([], |r| {
                let mut s = String::from(t);
                for i in 0..n {
                    let v: rusqlite::types::Value = r.get(i)?;
                    s.push_str(&format!("|{v:?}"));
                }
                Ok(s)
            })
            .unwrap();
        out.extend(rows.map(Result::unwrap));
    }
    out.sort();
    out
}

#[test]
fn a1_incremental_index_equals_clean_index() {
    let mut inc = Store::open_memory().unwrap();
    ingest(&mut inc, "pay.jsonl", "src/pay.atto");
    ingest(&mut inc, "actors.jsonl", "src/actors.atto");
    ingest(&mut inc, "pay_v2.jsonl", "src/pay_v2.atto"); // edit of src/pay.atto
    let mut clean = Store::open_memory().unwrap();
    ingest(&mut clean, "actors.jsonl", "src/actors.atto");
    ingest(&mut clean, "pay_v2.jsonl", "src/pay_v2.atto");
    assert_eq!(normalized(&inc), normalized(&clean));
    // and the edit is visible
    let ix = Index::new(&inc.conn);
    let g = ix.conditions("src/pay.atto:7").unwrap();
    assert_eq!(g["conditions"][0]["condition"], "value > 200");
}

#[test]
fn a2_unrelated_units_are_not_rewritten() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    ingest(&mut s, "actors.jsonl", "src/actors.atto");
    let snap = |s: &Store| -> Vec<(i64, i64)> {
        let mut st = s.conn.prepare("SELECT f.rowid, f.unit_id FROM flows f JOIN units u ON u.id=f.unit_id WHERE u.path='src/actors.atto' ORDER BY f.rowid").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let gen = |s: &Store| -> i64 {
        s.conn
            .query_row(
                "SELECT generation FROM units WHERE path='src/actors.atto'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    let (before, g0) = (snap(&s), gen(&s));
    assert!(!before.is_empty());
    ingest(&mut s, "pay_v2.jsonl", "src/pay_v2.atto");
    assert_eq!(snap(&s), before, "rows of an unrelated unit were rewritten");
    assert_eq!(gen(&s), g0, "unrelated unit's generation changed");
}

#[test]
fn a3_facts_are_compiler_native_and_shadowing_exact() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    let ix = Index::new(&s.conn);
    // `amount` exists in two functions; resolution is per-binding, not textual.
    let r = ix.references("charge#amount", 100).unwrap();
    assert!(r["references"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["unit"] == "src/pay.atto"));
    let lines: Vec<i64> = r["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["line"].as_i64().unwrap())
        .collect();
    assert!(lines.iter().all(|l| (21..=29).contains(l)), "{lines:?}");
    // overload-resolved, exact call target
    let c = ix.call_tree("process", false, 1, 50).unwrap();
    assert!(c["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["to"] == "calculate_tax" && e["certainty"] == "EXACT"));
}

#[test]
fn a6_failed_update_preserves_last_consistent_index() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    let before = normalized(&s);
    // Malformed: rejected by the reader before any write.
    let bad = fixture("pay_v2.jsonl").replacen("\"kind\":\"site\"", "\"kind\":\"bogus\"", 1);
    assert!(facts::parse(&bad).is_err());
    // A duplicate callable identity is now rejected by the reader itself.
    let dup_fn = |kind: &str| {
        let mut text = fixture("pay_v2.jsonl");
        let dup = text
            .lines()
            .find(|l| l.contains(&format!("\"kind\":\"{kind}\"")))
            .unwrap()
            .to_string();
        text.push_str(&dup);
        text.push('\n');
        text
    };
    assert!(facts::parse(&dup_fn("function")).is_err());
    // Well-formed for the reader but violates a store constraint
    // mid-transaction (duplicate guard key): the transaction must roll back.
    let unit = facts::parse(&dup_fn("guard")).unwrap();
    assert!(replace_unit(&mut s, &unit, None, 0, 0).is_err());
    assert_eq!(
        normalized(&s),
        before,
        "partial write survived a failed update"
    );
}

#[test]
fn a7_staleness_is_reported() {
    let dir = std::env::temp_dir().join(format!("atto-index-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/pay.atto"), fixture("src/pay.atto")).unwrap();
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    let st = atto_index::update::staleness(&s, &dir).unwrap();
    assert_eq!(st["fresh"], true, "{st}");
    std::fs::write(dir.join("src/pay.atto"), fixture("src/pay_v2.atto")).unwrap();
    std::fs::write(
        dir.join("src/new.atto"),
        "fnc main(): int {\n  return 0;\n}\n",
    )
    .unwrap();
    let st = atto_index::update::staleness(&s, &dir).unwrap();
    assert_eq!(st["fresh"], false);
    assert_eq!(st["stale"][0], "src/pay.atto");
    assert_eq!(st["unindexed"][0], "src/new.atto");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a9_evidence_classes_stay_distinguishable() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    ingest(&mut s, "rejected.jsonl", "src/rejected.atto");
    let ix = Index::new(&s.conn);
    let st = ix.status().unwrap();
    assert_eq!(st["rejected_units"][0]["unit"], "src/rejected.atto");
    let d = ix.describe("src/rejected.atto::main/0").unwrap();
    assert_eq!(d["coverage"], "partial");
    let p = ix.paths("src/pay.atto:7", None, &[], 10, 30).unwrap();
    for path in p["paths"].as_array().unwrap() {
        assert_eq!(
            path["feasibility"], "structural",
            "no path may be claimed proven"
        );
    }
    let r = ix.related("process#payable", "up", 12, 100).unwrap();
    let rels: Vec<&str> = r["related"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["relation"].as_str().unwrap())
        .collect();
    assert!(
        rels.contains(&"DIRECT_FLOW") && rels.contains(&"DERIVED"),
        "{rels:?}"
    );
}

#[test]
fn q_paths_lineage_slice_actors() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    ingest(&mut s, "actors.jsonl", "src/actors.atto");
    let ix = Index::new(&s.conn);
    let p = ix.paths("src/pay.atto:7", None, &[], 10, 30).unwrap();
    let path = &p["paths"][0];
    assert_eq!(
        path["sequence"],
        serde_json::json!(["main", "charge", "process", "apply_discount"])
    );
    let conds: Vec<(&str, bool)> = path["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["condition"].as_str().unwrap(),
                c["holds"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        conds,
        vec![
            ("amount <= 0", false),
            ("balance < amount", false),
            ("value > 100", true)
        ]
    );
    // avoid: no path that bypasses `charge`
    let p2 = ix
        .paths("src/pay.atto:7", None, &["charge".into()], 10, 30)
        .unwrap();
    assert!(p2["paths"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| !p["sequence"]
            .as_array()
            .unwrap()
            .contains(&Value::from("charge"))));
    // interprocedural lineage: payable <- apply_discount return <- value(param) ... <- amount
    let r = ix.related("process#payable", "up", 12, 100).unwrap();
    let names: Vec<String> = r["related"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| {
            x["node"]["name"]
                .as_str()
                .map(|n| format!("{}#{n}", x["node"]["fn"].as_str().unwrap_or("")))
        })
        .collect();
    for want in [
        "process#total",
        "process#subtotal",
        "process#amount",
        "apply_discount#value",
        "charge#amount",
    ] {
        assert!(
            names.iter().any(|n| n == want),
            "missing {want} in {names:?}"
        );
    }
    // backward slice of the discount line includes its controlling condition
    let sl = ix.slice("src/pay.atto:7", true, 12, 200).unwrap();
    assert_eq!(sl["control_conditions"][0]["condition"], "value > 100");
    // cross-actor lineage: k -> Counter.receive mail -> Counter.total
    let d = ix.related("main#k", "down", 12, 100).unwrap();
    assert!(
        d["related"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["node"]["kind"] == "field" && x["node"]["name"] == "Counter.total"),
        "{d}"
    );
    let a = ix.actors(Some("Counter")).unwrap();
    assert_eq!(a["actors"][0]["senders"][0]["from"], "main");
    // effects propagate through calls
    let e = ix.effects("main", 8).unwrap();
    assert!(e["transitive"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["effect"].as_str().unwrap().starts_with("io.write")));
    // read-only SQL escape hatch refuses writes
    assert!(ix.sql("DELETE FROM units", 10).is_err());
    assert!(ix
        .sql("WITH RECURSIVE r(f) AS (SELECT 'x') SELECT f FROM r", 10)
        .is_ok());
}

#[test]
fn a7_same_stat_changed_content_is_stale() {
    let dir = std::env::temp_dir().join(format!("atto-index-same-stat-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::create_dir(dir.join("src")).unwrap();
    let source = fixture("src/pay.atto");
    let mut changed = source.as_bytes().to_vec();
    changed[0] = if changed[0] == b'X' { b'Y' } else { b'X' };
    std::fs::write(dir.join("src/pay.atto"), &changed).unwrap();
    let stat = atto_index::update::scan(&dir).unwrap().remove(0);
    let mut s = Store::open_memory().unwrap();
    let unit = facts::parse(&fixture("pay.jsonl")).unwrap();
    replace_unit(&mut s, &unit, Some(&source), stat.size, stat.mtime_ns).unwrap();
    let status = atto_index::update::staleness(&s, &dir).unwrap();
    assert_eq!(status["fresh"], false);
    assert_eq!(status["stale"][0], "src/pay.atto");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opposite_guard_text_in_distinct_functions_is_not_an_infeasibility_proof() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    s.conn
        .execute(
            "UPDATE guards SET text='flag' WHERE text IN ('amount <= 0','value > 100')",
            [],
        )
        .unwrap();
    let p = Index::new(&s.conn)
        .paths("src/pay.atto:7", None, &[], 10, 30)
        .unwrap();
    let paths = p["paths"].as_array().unwrap();
    assert!(paths.iter().any(|p| p["opposite_text_hints"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "flag")));
    assert!(paths.iter().all(|p| p["feasibility"] == "structural"));
}
#[test]
fn local_mcp_does_not_promote_lineage_to_equality() {
    let mut s = Store::open_memory().unwrap();
    ingest(&mut s, "pay.jsonl", "src/pay.atto");
    let r = atto_index::mcp::call_tool(
        &s,
        None,
        "atto_index_related",
        &serde_json::json!({"target":"process#payable","direction":"up"}),
    )
    .unwrap();
    assert!(!r["related"].as_array().unwrap().is_empty());
    assert!(r["related"].as_array().unwrap().iter().all(|v| matches!(
        v["relation"].as_str(),
        Some("DIRECT_FLOW" | "RETURN_FLOW" | "DERIVED")
    )));
}
