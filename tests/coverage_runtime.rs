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
            "INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux','tree',7)",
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
        (4, "src/pay.atto::apply_discount/1/g0", "src/pay.atto", 6, 13),
    ] {
        runtime.execute("INSERT INTO cov_sites VALUES (?1,?2,?3,'region','f',?4,?5,?6)",
            params![map,ordinal,id,file,line,col]).unwrap();
    }
    // Correct key and position, but the wrong obligation category.
    runtime.execute("INSERT INTO cov_sites VALUES (?1,5,'src/pay.atto::charge/2','region','charge','src/pay.atto',21,5)",[&map]).unwrap();
    runtime.execute("INSERT INTO cov_sites VALUES (?1,6,'src/pay.atto::main/0','function','main','src/pay.atto',32,5)",[&map]).unwrap();
    drop(runtime);
    drop(store);
    let store = Store::open_readonly(&static_path).unwrap();
    store.attach_readonly("runtime", &runtime_path).unwrap();
    let v = coverage::gaps(&store, &map, -1, 100).unwrap();
    assert_eq!(v["gaps"].as_array().unwrap().len(), 6);
    for gap in &v["gaps"].as_array().unwrap()[1..5] {
        assert_eq!(gap["mapping"], "unmapped");
        assert_eq!(gap["static_candidates"], serde_json::json!([]));
    }
    assert_eq!(v["gaps"][5]["mapping"], "matched");
    assert_eq!(v["gaps"][5]["static_candidates"][0]["kind"], "function");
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
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
