use atto_index::{diagnostics, facts, ingest::replace_unit, mcp, store::Store, update::hex_sha256};
use serde_json::{json, Value};

fn fixture(path: &str, src: &str, pkg: &str, code: &str) -> facts::Unit {
    let header = json!({"kind":"unit","schema":facts::SCHEMA,"unit":path,"source_sha256":hex_sha256(src.as_bytes()),
        "compiler":"fixture","compiler_version":"1","outcome":"accepted","lines":2});
    let mut rows = vec![header];
    for (id, ns, line, callee) in [("a/0", "worker", 1, "b/0"), ("b/0", "other", 2, "a/0")] {
        let mut sites = vec![];
        if line == 1 {
            sites.push(json!({"code":code,"line":1,"relation":"may_trigger"}));
            sites.push(json!({"code":"E_B","line":1,"relation":"handles"}));
            sites.push(sites[0].clone());
        }
        rows.push(json!({"kind":"function","id":id,"qname":ns,"arity":0,"ret":"void","suspends":false,
            "coverage":"full","line":line,"end_line":line,"diagnostic_index_v1":{
            "package":pkg,"namespace":ns,"sites":sites,"fingerprints":{"interface":"a".repeat(64)}}}));
        rows.push(json!({"kind":"call","fn":id,"callee":callee,"call_kind":"call","certainty":"EXACT","line":line}));
    }
    facts::parse(
        &rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap()
}
fn put(s: &mut Store, path: &str, src: &str, pkg: &str, code: &str) {
    replace_unit(
        s,
        &fixture(path, src, pkg, code),
        Some(src),
        src.len() as i64,
        0,
    )
    .unwrap();
}
fn query(s: &Store, a: Value) -> Value {
    mcp::call_tool(s, None, diagnostics::TOOL, &a).unwrap()
}
#[test]
fn incremental_equals_clean_and_rejects_stale_pages() {
    let mut s = Store::open_memory().unwrap();
    put(&mut s, "a.atto", "a\nb", "org.a", "E_A");
    put(&mut s, "b.atto", "a\nb", "org.b", "E_A");
    let at = json!({"unit":"a.atto","line":1});
    let reverse = json!({"code":"E_A"});
    assert_eq!(query(&s, at.clone())["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        query(&s, reverse.clone())["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let first = query(&s, json!({"code":"E_A","limit":1}));
    assert_eq!(first["next_offset"], 1);
    let page = json!({"code":"E_A","generation":first["generation"],"offset":1});
    assert_eq!(query(&s, page.clone())["items"][0]["package"], "org.b");
    let call = query(&s, json!({"unit":"a.atto","line":2,"transitive":true}));
    assert_eq!(call["items"].as_array().unwrap().len(), 1);
    assert_eq!(call["items"][0]["relation"], "candidate_call");
    assert_eq!(
        query(
            &s,
            json!({"code":"E_A","namespace":"other","package":"org.b","transitive":true})
        )["items"],
        query(&s, json!({"unit":"b.atto","line":2,"transitive":true}))["items"]
    );
    let before = s.conn.total_changes();
    put(&mut s, "a.atto", "a\nb", "org.a", "E_A");
    assert_eq!(s.conn.total_changes(), before);
    let mut bad = fixture("a.atto", "x\nb", "org.a", "E_C");
    bad.records[0]["diagnostic_index_v1"]["sites"][0]["line"] = json!(2);
    assert!(replace_unit(&mut s, &bad, Some("x\nb"), 3, 0).is_err());
    assert_eq!(
        query(&s, reverse.clone())["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    put(&mut s, "a.atto", "x\nb", "org.a", "E_C");
    assert!(mcp::call_tool(&s, None, diagnostics::TOOL, &page).is_err());
    let mut clean = Store::open_memory().unwrap();
    put(&mut clean, "a.atto", "x\nb", "org.a", "E_C");
    put(&mut clean, "b.atto", "a\nb", "org.b", "E_A");
    for a in [at, reverse.clone(), json!({"code":"E_C","transitive":true})] {
        assert_eq!(query(&s, a.clone())["items"], query(&clean, a)["items"]);
    }
    s.remove_units(&["b.atto".into()]).unwrap();
    assert_eq!(query(&s, reverse)["items"], json!([]));
    s.conn
        .execute("UPDATE unit_fact_receipts SET fact_sha256='bad'", [])
        .unwrap();
    assert!(mcp::call_tool(&s, None, diagnostics::TOOL, &json!({"code":"E_C"})).is_err());
}
#[test]
fn admission_and_observed_rejection() {
    for a in [
        json!({"code":"E_X","offset":1}),
        json!({"unit":"../x","line":1}),
        json!({"unit":"x","line":0}),
        json!({"code":"X","limit":101}),
        json!({"code":"X","sql":"bad"}),
    ] {
        assert!(diagnostics::admit(&a).is_err());
    }
    let mut s = Store::open_memory().unwrap();
    let mut u = fixture("a.atto", "a\nb", "org.a", "E_A");
    u.records.clear();
    u.outcome = "rejected".into();
    u.diagnostic = Some(json!({"code":"E_X","line":2,"message":"private"}));
    replace_unit(&mut s, &u, Some("a\nb"), 3, 0).unwrap();
    let out = query(&s, json!({"code":"E_X"}));
    assert_eq!(out["items"][0]["relation"], "observed");
    assert!(!out.to_string().contains("private"));
}

#[test]
fn refresh_reports_moved_members_and_deletion() {
    use atto_index::ingest::{refresh_report, PreparedUnit};
    let mut s = Store::open_memory().unwrap();
    let unit = |src: &str, pkg: &str| PreparedUnit {
        unit: fixture("a.atto", src, pkg, "E_A"),
        source: src.to_string(),
        size: 3,
        mtime_ns: 0,
    };
    let (_, _, g, a) =
        refresh_report(&mut s, 0, &[unit("a\nb", "org.a")], &[], Some("one")).unwrap();
    assert_eq!(a["scope_count"], 2);
    let (_, _, g2, b) =
        refresh_report(&mut s, g, &[unit("a\nb", "org.a")], &[], Some("one")).unwrap();
    assert_eq!(g, g2);
    assert_eq!(b["scope_count"], 0);
    let (_, _, g3, c) =
        refresh_report(&mut s, g, &[unit("x\nb", "org.c")], &[], Some("one")).unwrap();
    assert_eq!(c["scope_count"], 4);
    assert!(refresh_report(&mut s, g, &[], &["a.atto".into()], Some("one")).is_err());
    let (_, _, _, d) = refresh_report(&mut s, g3, &[], &["a.atto".into()], Some("one")).unwrap();
    assert_eq!(d["scope_count"], 2);
    assert_eq!(query(&s, json!({"code":"E_A"}))["items"], json!([]));
}

#[test]
fn native_rejections_keep_exact_owner_and_unknown_positions() {
    let mut s = Store::open_memory().unwrap();
    let mut u = fixture("bad.atto", "a\nb", "org.a", "E_A");
    u.outcome = "rejected".into();
    let d = json!({"code":"E_NATIVE","line":1,"col":2,"message":"private source"});
    u.records[0]["rejected"] = d.clone();
    u.records[0]
        .as_object_mut()
        .unwrap()
        .remove("diagnostic_index_v1");
    u.diagnostic = Some(d);
    replace_unit(&mut s, &u, Some("a\nb"), 3, 0).unwrap();
    let matches = query(&s, json!({"code":"E_NATIVE"}));
    assert_eq!(matches["items"].as_array().unwrap().len(), 1);
    assert_eq!(matches["items"][0]["declaration"], "bad.atto::a/0");
    assert_eq!(matches["items"][0]["col"], 2);
    u.path = "java.atto".into();
    u.compiler = "atto-source.java".into();
    u.records.clear();
    u.diagnostic = Some(json!({"code":"E_JAVA_CHECK","line":0,"col":0}));
    replace_unit(&mut s, &u, Some("a\nb"), 3, 0).unwrap();
    let java = query(&s, json!({"code":"E_JAVA_CHECK"}));
    assert_eq!(java["items"].as_array().unwrap().len(), 1);
    assert!(java["items"][0]["line"].is_null());
    assert_eq!(
        query(&s, json!({"unit":"java.atto","line":1}))["items"],
        json!([])
    );
}

#[test]
fn duplicate_input_cannot_bypass_site_budget() {
    let mut s = Store::open_memory().unwrap();
    put(&mut s, "a.atto", "a\nb", "org.a", "E_KEEP");
    let mut u = fixture("a.atto", "x\nb", "org.a", "E_NEW");
    let sites = &mut u.records[0]["diagnostic_index_v1"]["sites"];
    *sites = Value::Array(vec![sites[0].clone(); 4097]);
    let generation = s.generation().unwrap();
    assert!(replace_unit(&mut s, &u, Some("x\nb"), 3, 0)
        .err()
        .is_some_and(|e| e.contains("diagnostic input budget")));
    assert_eq!(s.generation().unwrap(), generation);
    assert_eq!(
        query(&s, json!({"code":"E_KEEP"}))["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn changed_function_keeps_unrelated_edges_and_removes_disappearing_members() {
    let mut s = Store::open_memory().unwrap();
    let make = |src: &str, code: &str| {
        let mut u = fixture("a.atto", src, "org.a", code);
        u.records[2]["diagnostic_index_v1"]["sites"] =
            json!([{"line":2,"col":1,"code":"E_FIXED","relation":"emits"}]);
        u
    };
    replace_unit(&mut s, &make("a\nb", "E_OLD"), Some("a\nb"), 3, 0).unwrap();
    s.conn
        .execute_batch(
            "CREATE TEMP TRIGGER stable_delete BEFORE DELETE ON diagnostic_sites
        WHEN OLD.code IN ('E_FIXED','E_B') BEGIN SELECT RAISE(ABORT,'unnecessary delete'); END;
        CREATE TEMP TRIGGER stable_insert BEFORE INSERT ON diagnostic_sites
        WHEN NEW.code IN ('E_FIXED','E_B') BEGIN SELECT RAISE(ABORT,'unnecessary insert'); END;
        CREATE TEMP TRIGGER stable_update BEFORE UPDATE ON diagnostic_sites
        BEGIN SELECT RAISE(ABORT,'unnecessary update'); END;",
        )
        .unwrap();
    replace_unit(&mut s, &make("x\nb", "E_NEW"), Some("x\nb"), 3, 0).unwrap();
    assert_eq!(query(&s, json!({"code":"E_OLD"}))["items"], json!([]));
    assert_eq!(query(&s, json!({"code":"E_NEW"}))["items"][0]["line"], 1);
    assert_eq!(
        query(&s, json!({"code":"E_FIXED"}))["items"][0]["namespace"],
        "other"
    );
    s.conn
        .execute_batch(
            "DROP TRIGGER stable_delete; DROP TRIGGER stable_insert; DROP TRIGGER stable_update;",
        )
        .unwrap();
    let mut u = make("y\nb", "E_NEXT");
    u.records[2]
        .as_object_mut()
        .unwrap()
        .remove("diagnostic_index_v1");
    let d = u.records[0]["diagnostic_index_v1"].as_object_mut().unwrap();
    d.remove("package");
    assert!(replace_unit(&mut s, &u, Some("y\nb"), 3, 0).is_err());
    assert_eq!(query(&s, json!({"code":"E_FIXED"}))["items"][0]["line"], 2);
    u.records[0]["diagnostic_index_v1"]
        .as_object_mut()
        .unwrap()
        .remove("namespace");
    replace_unit(&mut s, &u, Some("y\nb"), 3, 0).unwrap();
    assert_eq!(query(&s, json!({"code":"E_FIXED"}))["items"], json!([]));
    assert_eq!(
        query(&s, json!({"code":"E_NEXT"}))["items"][0]["package"],
        ""
    );
}

#[test]
fn rust_checked_overflow_stream_round_trips_through_both_queries() {
    // Captured from the parser, checker and exporter in atto-source.rs.
    let src =
        "fnc scale(int x): int {\n return (x + 1) * 2;\n}\nfnc main(): int { return scale(2); }";
    let u = facts::parse(include_str!("fixtures/checked_overflow.jsonl")).unwrap();
    let mut s = Store::open_memory().unwrap();
    replace_unit(&mut s, &u, Some(src), src.len() as i64, 0).unwrap();
    let forward = query(&s, json!({"unit":"main.atto","line":2}));
    let reverse = query(&s, json!({"code":"E_INT_OVERFLOW"}));
    assert_eq!(forward, reverse);
    assert_eq!(forward["items"].as_array().unwrap().len(), 2);
    assert_eq!(forward["items"][0]["col"], 9);
    assert_eq!(forward["items"][1]["col"], 17);
    assert_eq!(forward["items"][1]["relation"], "may_trigger");
    let calls = query(&s, json!({"unit":"main.atto","line":4,"transitive":true}));
    assert_eq!(calls["items"].as_array().unwrap().len(), 1);
    assert_eq!(calls["items"][0]["relation"], "candidate_call");
    assert_eq!(calls["items"][0]["col"], 26);
    assert_eq!(calls["items"][0]["code"], "E_INT_OVERFLOW");
    assert_eq!(calls["complete"], false);
}

#[test]
fn actor_filter_uses_the_checked_declaration_owner() {
    let mut s = Store::open_memory().unwrap();
    let mut u = fixture("a.atto", "a\nb", "org.a", "E_A");
    u.records[0]["owner"] = json!("actor:Worker");
    u.records[2]["owner"] = json!("class:Worker");
    replace_unit(&mut s, &u, Some("a\nb"), 3, 0).unwrap();
    let out = query(&s, json!({"actor":"Worker","code":"E_A","transitive":true}));
    assert_eq!(out["items"][0]["actor"], "Worker");
    assert!(out["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["line"] == 1));
    let miss = query(
        &s,
        json!({"actor":"Worker","unit":"a.atto","line":2,"transitive":true}),
    );
    assert_eq!(miss["items"], json!([]));
}

#[test]
fn scoped_lookup_of_common_code_across_ten_thousand_exports() {
    // Query-only benchmark. Build a synthetic committed projection without
    // measuring compiler startup, source scanning or artifact publication.
    let s = Store::open_memory().unwrap();
    s.conn
        .execute_batch(
            "
        BEGIN;
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
            SELECT i,i||'.atto','s','bench','1','atto-index-facts-v1','accepted',1,0 FROM n;
        INSERT INTO unit_fact_receipts SELECT id,'receipt' FROM units;
        INSERT INTO diagnostic_exports SELECT id,'org.demo@1.0.0','ns'||id FROM units;
        INSERT INTO diagnostic_members SELECT id,path||'::f','','',
            '{\"source\":\"s\"}','receipt' FROM units;
        INSERT INTO diagnostic_sites SELECT id,path||'::f',1,2,'E_X','may_trigger' FROM units;
        COMMIT;",
        )
        .unwrap();
    let mut samples = vec![];
    for i in 1..=31 {
        let n = (i * 313) % 10000 + 1;
        let request = json!({"code":"E_X","package":"org.demo@1.0.0","namespace":format!("ns{n}")});
        let start = std::time::Instant::now();
        let out = query(&s, request);
        samples.push(start.elapsed());
        assert_eq!(out["items"].as_array().unwrap().len(), 1);
        assert_eq!(out["items"][0]["unit"], format!("{n}.atto"));
    }
    samples.sort_unstable();
    eprintln!(
        "10k scoped diagnostic lookup median {:?}, p95 {:?}",
        samples[15], samples[29]
    );
}

#[test]
fn contract_delta_follows_cycle_and_old_edges_without_reporting_file_hash_noise() {
    use atto_index::ingest::{refresh_report, PreparedUnit};
    let mut s = Store::open_memory().unwrap();
    let prepare = |src: &str, code: &str| PreparedUnit {
        unit: fixture("a.atto", src, "org.a", code),
        source: src.into(),
        size: 3,
        mtime_ns: 0,
    };
    let (_, _, g, _) =
        refresh_report(&mut s, 0, &[prepare("a\nb", "E_ONE")], &[], Some("same")).unwrap();
    let (_, _, g, report) =
        refresh_report(&mut s, g, &[prepare("c\nb", "E_TWO")], &[], Some("same")).unwrap();
    let delta = &report["contract_delta"];
    assert_eq!(delta["declaration_count"], 1);
    assert_eq!(
        delta["declarations"][0]["changed_fields"],
        json!(["diagnostics"])
    );
    assert_eq!(delta["upstream_callers"], json!(["a.atto::b/0"]));
    assert_eq!(delta["affected_scopes"], json!([{"package":"org.a","namespace":"other"},{"package":"org.a","namespace":"worker"}]));
    assert_eq!(delta["unresolved_scope"], false);
    assert_eq!(delta["truncated"], false);
    let mut next = prepare("d\nb", "E_TWO");
    next.unit.records.remove(3);
    let (_, _, _, report) = refresh_report(&mut s, g, &[next], &[], Some("same")).unwrap();
    let delta = &report["contract_delta"];
    assert_eq!(delta["declaration_count"], 0);
    assert_eq!(delta["changed_callers"], json!(["a.atto::b/0"]));
    assert_eq!(delta["upstream_callers"], json!(["a.atto::a/0"]));
}

#[test]
fn seeded_incremental_refresh_matches_clean_diagnostics() {
    use atto_index::ingest::{refresh_report, PreparedUnit};
    use std::collections::BTreeMap;
    let prepare = |path: &str, revision: u32| {
        let source = format!("edit {revision}\ncaller");
        let package = if revision & 1 == 0 { "org.a" } else { "org.b" };
        let code = if revision & 2 == 0 { "E_A" } else { "E_X" };
        let mut unit = fixture(path, &source, package, code);
        if revision & 4 != 0 {
            unit.records.remove(3);
        }
        if revision & 8 != 0 {
            unit.records[0]["diagnostic_index_v1"]["namespace"] = json!("moved");
        }
        PreparedUnit { unit, size: source.len() as i64, source, mtime_ns: 0 }
    };
    let mut seed = 0x218cafeu32;
    let mut current = BTreeMap::<String, u32>::new();
    let mut incremental = Store::open_memory().unwrap();
    let mut generation = 0;
    for step in 0..64 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let path = format!("unit{}.atto", (seed >> 12) % 5);
        let mut removed = vec![];
        let mut changed = vec![];
        if seed >> 30 == 0 && current.remove(&path).is_some() {
            removed.push(path.clone());
        } else {
            current.insert(path.clone(), seed);
            changed.push(prepare(&path, seed));
        }
        generation = refresh_report(&mut incremental, generation, &changed, &removed, Some("same")).unwrap().2;
        let mut clean = Store::open_memory().unwrap();
        let all: Vec<_> = current.iter().map(|(p, r)| prepare(p, *r)).collect();
        refresh_report(&mut clean, 0, &all, &[], Some("same")).unwrap();
        for args in [
            json!({"unit":path,"line":1}),
            json!({"unit":path,"line":2,"transitive":true}),
            json!({"code":"E_A","transitive":true}),
            json!({"code":"E_X","package":"org.a","namespace":"worker"}),
            json!({"code":"E_X","transitive":true}),
            json!({"code":"E_B"}),
        ] {
            let actual = query(&incremental, args.clone());
            let expected = query(&clean, args.clone());
            assert_eq!(actual["items"], expected["items"], "step {step}, {args}");
            assert!(actual["next_offset"].is_null());
        }
    }
}

#[test]
fn pinned_document_rejects_stale_empty_pages_and_maps_scalar_columns() {
    let mut s = Store::open_memory().unwrap();
    let src = "x😀z\r\nb";
    let mut unit = fixture("a.atto", src, "org.a", "E_A");
    unit.compiler = "atto-source.rs".into();
    let sites = unit.records[0]["diagnostic_index_v1"]["sites"].as_array_mut().unwrap();
    for site in sites { site["col"] = json!(3); }
    replace_unit(&mut s, &unit, Some(src), src.len() as i64, 0).unwrap();
    let request = json!({"unit":"a.atto","line":1,"source_sha256":unit.sha256});
    let hits = query(&s,request.clone());
    assert_eq!(hits["items"][0]["utf16_position"], json!({"line":0,"character":3}));
    let mut empty = request;
    empty["line"] = json!(2);
    assert_eq!(query(&s, empty.clone())["items"], json!([]));
    put(&mut s,"a.atto","a\nb","org.a","E_B");
    assert!(mcp::call_tool(&s,None,diagnostics::TOOL,&empty).is_err());
    assert!(diagnostics::admit(&json!({"code":"E_A","source_sha256":unit.sha256})).is_err());
}
