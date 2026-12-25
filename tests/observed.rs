//! Runtime-informed static queries on real compiler output.
//! tests/fixtures/observed/: pay.facts.jsonl and pay.map.json come from one
//! `attoc --coverage=full --index` compile (atto-source.rs), and pay.run.json
//! holds the counters from actually executing that guest (stdout "130\n").

use std::path::{Path, PathBuf};

use atto_index::query::Index;
use atto_index::store::Store;
use rusqlite::params;
use serde_json::Value;

fn fx(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/observed")
            .join(name),
    )
    .unwrap()
}

fn tmp(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "atto-index-observed-{}-{tag}-{n}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&p);
    p
}

/// Static index from the compiler facts, runtime DB from the real map + counters.
fn setup(bind_manifest: bool) -> (PathBuf, PathBuf) {
    let static_path = tmp("static");
    let mut store = Store::open(&static_path).unwrap();
    let facts = atto_index::facts::parse(&fx("pay.facts.jsonl")).unwrap();
    atto_index::ingest::replace_unit(&mut store, &facts, Some(&fx("src/pay.atto")), 0, 0).unwrap();
    let manifest = atto_index::coverage::manifest_report(&store).unwrap()["static_manifest_sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let map: Value = serde_json::from_str(&fx("pay.map.json")).unwrap();
    assert_eq!(
        map["build"]["static_manifest_sha256"],
        manifest.as_str(),
        "same-compilation map must bind this index"
    );
    let run: Value = serde_json::from_str(&fx("pay.run.json")).unwrap();
    let runtime_path = tmp("runtime");
    let rt = rusqlite::Connection::open(&runtime_path).unwrap();
    rt.execute_batch(include_str!("fixtures/coverage_v1.sql"))
        .unwrap();
    let mut payload = map.clone();
    if !bind_manifest {
        payload["build"]["static_manifest_sha256"] = Value::from("0".repeat(64));
    }
    let map_id = "a".repeat(64);
    rt.execute("INSERT INTO cov_maps(map_id,payload,backend,target,source_tree,site_count) VALUES(?1,?2,'atto-source.rs','wasm32',?3,?4)",
        params![map_id, payload.to_string(), map["build"]["source_tree"].as_str().unwrap(), map["sites"].as_array().unwrap().len() as i64]).unwrap();
    for (i, s) in map["sites"].as_array().unwrap().iter().enumerate() {
        rt.execute(
            "INSERT INTO cov_sites VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                map_id,
                i as i64,
                s["semantic_id"].as_str(),
                s["kind"].as_str(),
                s["symbol"].as_str(),
                s["file"].as_str(),
                s["line"].as_i64(),
                s["column"].as_i64()
            ],
        )
        .unwrap();
    }
    rt.execute(
        "INSERT INTO cov_runs VALUES('run-1',?1,'pay-main',1,1,'0','f')",
        params![map_id],
    )
    .unwrap();
    for (i, c) in run["counters"].as_array().unwrap().iter().enumerate() {
        let c = c.as_i64().unwrap();
        if c > 0 {
            rt.execute(
                "INSERT INTO cov_hits VALUES('run-1',?1,?2,?3)",
                params![map_id, i as i64, c],
            )
            .unwrap();
        }
    }
    (static_path, runtime_path)
}

fn index(static_path: &Path, runtime_path: &Path) -> Store {
    let s = Store::open_readonly(static_path).unwrap();
    s.attach_readonly("runtime", runtime_path).unwrap();
    s
}

#[test]
fn explains_why_lines_did_not_run() {
    let (sp, rp) = setup(true);
    let store = index(&sp, &rp);
    let ix = Index::new(&store.conn);
    // charge(500, 120): `amount <= 0` never held, so the early return never ran.
    let r = ix.explain_non_execution("src/pay.atto:23").unwrap();
    assert_eq!(r["evidence"], "NOT_OBSERVED", "{r:#}");
    assert_eq!(r["function_evidence"], "OBSERVED");
    assert_eq!(
        r["blocking_guard"]["requires"][0]["condition"], "amount <= 0",
        "{r:#}"
    );
    // apply_discount took `value > 100`, so its fall-through return never ran:
    // no guard blocks it (an earlier return did).
    let r = ix.explain_non_execution("src/pay.atto:9").unwrap();
    assert_eq!(r["evidence"], "NOT_OBSERVED");
    assert!(r["blocking_guard"].is_null(), "{r:#}");
    assert!(
        r["verdict"].as_str().unwrap().contains("earlier return"),
        "{r:#}"
    );
    // and the taken line is OBSERVED
    assert_eq!(
        ix.explain_non_execution("src/pay.atto:7").unwrap()["evidence"],
        "OBSERVED"
    );
}

#[test]
fn observed_slice_labels_every_statement() {
    let (sp, rp) = setup(true);
    let store = index(&sp, &rp);
    let ix = Index::new(&store.conn);
    let v = ix.observed_slice("src/pay.atto:18", true, 12, 200).unwrap();
    assert_eq!(v["slice_kind"], "coverage-constrained static slice");
    let by_line: std::collections::BTreeMap<i64, String> = v["statements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["at"]
                    .as_str()
                    .unwrap()
                    .rsplit_once(':')
                    .unwrap()
                    .1
                    .parse()
                    .unwrap(),
                s["evidence"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(by_line[&7], "OBSERVED");
    assert_eq!(by_line[&9], "NOT_OBSERVED");
    assert_eq!(by_line[&18], "OBSERVED");
    assert_eq!(
        by_line[&12], "OBSERVED",
        "declaration line uses the function-entry probe: {by_line:?}"
    );
}

#[test]
fn evidence_from_another_build_never_counts() {
    let (sp, rp) = setup(false); // map bound to a different manifest
    let store = index(&sp, &rp);
    let ix = Index::new(&store.conn);
    let r = ix.explain_non_execution("src/pay.atto:7").unwrap();
    assert_eq!(
        r["evidence"], "UNKNOWN",
        "stale evidence must not count: {r:#}"
    );
    assert_eq!(r["evidence_maps"].as_array().unwrap().len(), 0);
    // and without any runtime attached the query refuses instead of guessing
    let bare = Store::open_readonly(&sp).unwrap();
    assert!(Index::new(&bare.conn)
        .explain_non_execution("src/pay.atto:7")
        .is_err());
}
