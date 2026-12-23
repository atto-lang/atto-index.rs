use atto_index::{coverage, store::Store};
use rusqlite::params;
#[test]
fn exact_manifest_and_assertion_gap_queries() {
    let root = std::env::temp_dir().join(format!("atto-index-runtime-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let static_path = root.join("static.sqlite");
    let runtime_path = root.join("runtime.sqlite");
    let mut store = Store::open(&static_path).unwrap();
    let input = include_str!("fixtures/pay.jsonl")
        .lines()
        .map(|line| {
            let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v["kind"] == "site" && v["fn"] == "calculate_tax/1" {
                v["id"] = serde_json::json!("calculate_tax/1/site/0");
            }
            v.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let facts = atto_index::facts::parse(&input).unwrap();
    atto_index::ingest::replace_unit(&mut store, &facts, None, 0, 0).unwrap();
    let digest = coverage::manifest_report(&store).unwrap()["static_manifest_sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    let runtime = rusqlite::Connection::open(&runtime_path).unwrap();
    runtime
        .execute_batch(include_str!("fixtures/coverage_v1.sql"))
        .unwrap();
    let map = "a".repeat(64);
    let payload = serde_json::json!({"build":{"static_manifest_sha256":digest}}).to_string();
    runtime
        .execute(
            "INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux','tree',5)",
            params![map, payload],
        )
        .unwrap();
    runtime.execute("INSERT INTO cov_sites VALUES (?1,0,'src/pay.atto::calculate_tax/1/site/0','error','f','src/pay.atto',2,3)",[&map]).unwrap();
    runtime
        .execute(
            "INSERT INTO cov_sites VALUES (?1,1,'unknown','cleanup','f','src/pay.atto',2,1)",
            [&map],
        )
        .unwrap();
    runtime
        .execute(
            "INSERT INTO cov_runs VALUES ('r',?1,'test',1,1,'0','fp')",
            [&map],
        )
        .unwrap();
    runtime
        .execute(
            "INSERT INTO cov_hits VALUES ('r',?1,0,1),('r',?1,1,1)",
            [&map],
        )
        .unwrap();
    runtime
        .execute(
            "INSERT INTO cov_assertions VALUES ('r',?1,1,'released',1)",
            [&map],
        )
        .unwrap();
    // Each key exists, but one independent location component is wrong.
    for (ordinal, id, file, line, col) in [
        (2, "src/pay.atto::apply_discount/1", "src/other.atto", 5, 5),
        (3, "src/pay.atto::process/1", "src/pay.atto", 13, 5),
        (
            4,
            "src/pay.atto::apply_discount/1/g0",
            "src/pay.atto",
            6,
            13,
        ),
    ] {
        runtime
            .execute(
                "INSERT INTO cov_sites VALUES (?1,?2,?3,'region','f',?4,?5,?6)",
                params![map, ordinal, id, file, line, col],
            )
            .unwrap();
    }
    // Separate map: inspect every site, even a successfully observed site.
    let audit_map = "b".repeat(64);
    runtime
        .execute(
            "INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux',?3,8)",
            params![audit_map, payload, "d".repeat(40)],
        )
        .unwrap();
    for (ordinal, key, kind, file, line, col) in [
        (
            0,
            "src/pay.atto::calculate_tax/1/site/0",
            "region",
            "src/pay.atto",
            2,
            3,
        ),
        (
            1,
            "src/pay.atto::calculate_tax/1@2:3#region",
            "region",
            "src/pay.atto",
            2,
            3,
        ),
        (
            2,
            "src/pay.atto::calculate_tax/1",
            "function",
            "other.atto",
            1,
            5,
        ),
        (
            3,
            "src/pay.atto::process/1",
            "region",
            "src/pay.atto",
            12,
            5,
        ),
        (
            4,
            "src/pay.atto::apply_discount/1",
            "function",
            "src/pay.atto",
            5,
            6,
        ),
        (
            5,
            "src/pay.atto::charge/2",
            "function",
            "src/pay.atto",
            21,
            5,
        ),
        (6, "src/pay.atto::main/0", "cleanup", "src/pay.atto", 32, 5),
        (
            7,
            "src/pay.atto::calculate_tax/1#amount@0",
            "error",
            "src/pay.atto",
            1,
            5,
        ),
    ] {
        runtime
            .execute(
                "INSERT INTO cov_sites VALUES (?1,?2,?3,?4,'f',?5,?6,?7)",
                params![audit_map, ordinal, key, kind, file, line, col],
            )
            .unwrap();
    }
    runtime
        .execute(
            "INSERT INTO cov_runs VALUES ('audit-run',?1,'test',1,1,'0','fp')",
            [&audit_map],
        )
        .unwrap();
    runtime
        .execute(
            "INSERT INTO cov_hits VALUES ('audit-run',?1,0,1)",
            [&audit_map],
        )
        .unwrap();
    drop(runtime);
    drop(store);
    let store = Store::open_readonly(&static_path).unwrap();
    store.attach_readonly("runtime", &runtime_path).unwrap();
    let v = coverage::gaps(&store, &map, -1, 100).unwrap();
    assert_eq!(v["gaps"].as_array().unwrap().len(), 4);
    for gap in &v["gaps"].as_array().unwrap()[1..] {
        assert_eq!(gap["mapping"], "unmapped");
        assert_eq!(gap["static_candidates"], serde_json::json!([]));
    }
    assert_eq!(v["gaps"][0]["mapping"], "matched");
    assert_eq!(v["gaps"][0]["static_candidates"][0]["kind"], "site");
    assert_eq!(v["gaps"][0]["covered"], true);
    assert_eq!(v["gaps"][0]["has_eligible_assertion"], false);
    for (tool, args, expected) in [
        (
            "atto_index_coverage_manifest",
            serde_json::json!({}),
            coverage::manifest_report(&store).unwrap(),
        ),
        (
            "atto_index_coverage_maps",
            serde_json::json!({"limit":100}),
            coverage::maps(&store, "", 100).unwrap(),
        ),
        (
            "atto_index_coverage_gaps",
            serde_json::json!({"map_id":map,"limit":100}),
            v.clone(),
        ),
    ] {
        assert_eq!(
            atto_index::mcp::call_tool(&store, None, tool, &args).unwrap(),
            expected
        );
        assert!(store.conn.is_autocommit(), "query leaked transaction");
    }
    assert_eq!(
        coverage::maps(&store, "", 100).unwrap()["maps"][0]["matches_manifest"],
        true
    );
    let first = coverage::links(&store, &audit_map, -1, 2).unwrap();
    assert_eq!(first["truncated"], true);
    assert_eq!(first["next_after"], 1);
    assert_eq!(first["links"][0]["mapping"], "matched");
    assert_eq!(first["links"][0]["covered"], true);
    assert_eq!(first["links"][1]["mapping"], "unmapped");
    assert_eq!(
        first["links"][1]["mapping_reason"],
        "no_exact_key_unit_and_position"
    );
    let second = coverage::links(&store, &audit_map, 1, 2).unwrap();
    assert_eq!(second["truncated"], true);
    assert_eq!(second["links"][0]["mapping"], "unmapped");
    assert_eq!(
        second["links"][1]["mapping_reason"],
        "incompatible_static_kind_or_owner"
    );
    let third = coverage::links(&store, &audit_map, 3, 2).unwrap();
    assert_eq!(third["truncated"], true);
    assert_eq!(
        third["links"][0]["mapping_reason"],
        "no_exact_key_unit_and_position"
    );
    assert_eq!(third["links"][1]["mapping"], "matched");
    let fourth = coverage::links(&store, &audit_map, 5, 2).unwrap();
    assert_eq!(fourth["truncated"], false);
    for link in fourth["links"].as_array().unwrap() {
        assert_eq!(link["mapping"], "unmapped");
        assert_eq!(link["mapping_reason"], "incompatible_static_kind_or_owner");
        assert_eq!(link["static_candidates"], serde_json::json!([]));
    }
    let full = coverage::links(&store, &audit_map, -1, 30).unwrap();
    let args = serde_json::json!({"map_id":audit_map,"limit":30});
    assert_eq!(
        atto_index::mcp::call_tool(&store, None, "atto_index_coverage_links", &args).unwrap(),
        full
    );
    assert_eq!(
        atto_index::web_queries::query(
            &store,
            &format!("FROM coverage.links WHERE map_id eq \"{audit_map}\" LIMIT 30")
        )
        .unwrap(),
        full
    );
    assert_eq!(atto_index::mcp::call_tool(&store,None,"execute_aql",&serde_json::json!({"query":format!("call atto_index_coverage_links\nmap_id = \"{audit_map}\"\nlimit = 30")})).unwrap(),full);
    let snapshot = coverage::pr_snapshot(&store).unwrap();
    let mut request = serde_json::json!({"map_id":audit_map,"source_tree":"d".repeat(40),
        "static_manifest_sha256":snapshot["static_manifest_sha256"],
        "snapshot_id":snapshot["snapshot_id"],
        "affected_functions":["src/pay.atto::calculate_tax/1","src/pay.atto::missing/0"],
        "expected_tests":["unobserved","test"]});
    let priority = coverage::pr_affected_sites(&store, &request).unwrap();
    assert_eq!(
        priority["priority_request"]["affected_sites"],
        serde_json::json!(["src/pay.atto::calculate_tax/1/site/0"])
    );
    assert_eq!(
        priority["priority_request"]["expected_tests"],
        serde_json::json!(["test", "unobserved"])
    );
    assert_eq!(
        priority["unknown_affected_functions"],
        serde_json::json!(["src/pay.atto::missing/0"])
    );
    assert_eq!(priority["unmapped_or_unsupported_map_sites"], 6);
    assert_eq!(priority["can_skip_tests"], false);
    assert!(store.conn.is_autocommit());
    request["snapshot_id"] = serde_json::json!("0".repeat(64));
    assert!(coverage::pr_affected_sites(&store, &request).is_err());
    request["snapshot_id"] = snapshot["snapshot_id"].clone();
    request["source_tree"] = serde_json::json!("e".repeat(40));
    assert!(coverage::pr_affected_sites(&store, &request).is_err());
    request["source_tree"] = serde_json::json!("d".repeat(40));
    request["expected_tests"] = serde_json::json!(["test", "test"]);
    assert!(coverage::pr_affected_sites(&store, &request).is_err());
    assert!(store.conn.is_autocommit());
    assert!(coverage::links(&store, &audit_map, -1, 0).is_err());
    assert!(coverage::links(&store, &"c".repeat(64), -1, 30).is_err());
    assert!(store.conn.is_autocommit());
    drop(store);
    let writer = Store::open(&static_path).unwrap();
    writer
        .conn
        .execute("UPDATE units SET sha256=?1", ["b".repeat(64)])
        .unwrap();
    drop(writer);
    let store = Store::open_readonly(&static_path).unwrap();
    store.attach_readonly("runtime", &runtime_path).unwrap();
    assert!(coverage::gaps(&store, &map, -1, 100).is_err());
    assert!(coverage::links(&store, &audit_map, -1, 100).is_err());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
