use atto_index::{agent_evidence, agent_profile, coverage, facts, ingest, store::Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const FIELDS: &[&str] = &[
    "catalog_sha256", "settings_sha256", "snapshot_id", "static_manifest_sha256",
    "source_tree", "compiler", "compiler_version", "compiler_git_sha",
    "compiler_sha256", "config_sha256", "artifact_sha256", "backend", "target",
];

fn context(expected: &Value) -> String {
    let values: Vec<_> = FIELDS.iter().map(|k| &expected[*k]).collect();
    format!("{:x}", Sha256::digest(serde_json::to_vec(&json!(["atto-agent-evidence-context-v1",values])).unwrap()))
}

fn fixture() -> (Store, Value) {
    let mut store = Store::open_memory().unwrap();
    let lines = include_str!("fixtures/pay.jsonl").lines().map(|line| {
        let mut value: Value = serde_json::from_str(line).unwrap();
        if value["kind"] == "unit" {
            value["compiler_git_sha"] = json!("a".repeat(40));
        }
        value.to_string()
    }).collect::<Vec<_>>().join("\n");
    ingest::replace_unit(&mut store,&facts::parse(&lines).unwrap(),None,0,0).unwrap();
    let snapshot = coverage::pr_snapshot(&store).unwrap();
    let cat = agent_profile::catalog().unwrap();
    let entries: Vec<_> = cat["contract"]["agent"].as_object().unwrap().iter().map(|(k,v)| json!([k,v])).collect();
    let profile = agent_profile::validate(&json!(entries)).unwrap();
    let (compiler, version): (String,String) = store.conn.query_row("SELECT compiler,compiler_version FROM units",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    let expected = json!({"catalog_sha256":profile["catalog_sha256"],"settings_sha256":profile["settings_sha256"],
        "snapshot_id":snapshot["snapshot_id"],"static_manifest_sha256":snapshot["static_manifest_sha256"],
        "source_tree":"b".repeat(40),"compiler":compiler,"compiler_version":version,"compiler_git_sha":"a".repeat(40),
        "compiler_sha256":"c".repeat(64),"config_sha256":"d".repeat(64),"artifact_sha256":"e".repeat(64),"backend":"llvm","target":"linux"});
    let id = context(&expected);
    let request = json!({"entries":entries,"expected":expected,"rule_receipts":[{"rule":"explicit_effects","authority":"compiler","context_id":id,"outcome":"PASS","evidence_sha256":"f".repeat(64)}],"test_evidence":null});
    (store, request)
}

#[test]
fn declared_receipt_never_certifies_and_each_identity_change_rejects_replay() {
    let (store, request) = fixture();
    let report = agent_evidence::assess(&store,&request).unwrap();
    assert_eq!(report["compliance"],"NOT_VERIFIED");
    assert_eq!(report["merge_eligible"],false);
    assert_eq!(report["can_skip_tests"],false);
    let row = report["rules"].as_array().unwrap().iter().find(|r|r["rule"]=="explicit_effects").unwrap();
    assert_eq!(row["state"],"DECLARED_MATCH");
    assert_eq!(row["declared_outcome"],"PASS");
    for key in FIELDS {
        let mut bad = request.clone();
        let value = bad["expected"][*key].as_str().unwrap();
        let replacement = if value.len()==40 || value.len()==64 { "9".repeat(value.len()) } else { format!("{value}-wrong") };
        bad["expected"][*key] = json!(replacement);
        assert!(agent_evidence::assess(&store,&bad).is_err(), "{key}");
        assert!(store.conn.is_autocommit());
    }
    let mut bad = request.clone();
    bad["rule_receipts"] = json!([request["rule_receipts"][0],request["rule_receipts"][0]]);
    assert!(agent_evidence::assess(&store,&bad).is_err());
    bad = request.clone();
    bad["rule_receipts"][0]["authority"] = json!("qualification");
    assert!(agent_evidence::assess(&store,&bad).is_err());
    bad = request.clone();
    bad["rule_receipts"][0]["outcome"] = json!("PROVEN");
    assert!(agent_evidence::assess(&store,&bad).is_err());
    assert_eq!(atto_index::mcp::call_tool(&store,None,"atto_index_agent_evidence",&request).unwrap(),report);
    assert!(store.conn.is_autocommit());
}

#[test]
fn coverage_hit_without_eligible_assertion_is_not_evidence() {
    let (store, mut request) = fixture();
    let map = "7".repeat(64);
    request["test_evidence"] = json!({"context_id":context(&request["expected"]),"map_id":map,
        "expected_assertions":[{"test_id":"test","semantic_id":"src/pay.atto::main/0","contract_id":"contract"}]});
    assert!(agent_evidence::assess(&store,&request).is_err());
    let root = std::env::temp_dir().join(format!("atto-agent-evidence-{}.sqlite",std::process::id()));
    assert!(!root.exists());
    let runtime = rusqlite::Connection::open(&root).unwrap();
    runtime.execute_batch(include_str!("fixtures/coverage_v1.sql")).unwrap();
    let payload = json!({"build":{"static_manifest_sha256":request["expected"]["static_manifest_sha256"]}}).to_string();
    runtime.execute("INSERT INTO cov_maps VALUES (?1,?2,'llvm','linux',?3,1)",rusqlite::params![map,payload,"b".repeat(40)]).unwrap();
    runtime.execute("INSERT INTO cov_sites VALUES (?1,0,'src/pay.atto::main/0','function','f','src/pay.atto',32,5)",[&map]).unwrap();
    runtime.execute("INSERT INTO cov_runs VALUES ('run',?1,'test',1,1,'0','fp')",[&map]).unwrap();
    runtime.execute("INSERT INTO cov_hits VALUES ('run',?1,0,1)",[&map]).unwrap();
    store.attach_readonly("runtime",&root).unwrap();
    let test_state = |report: &Value| report["rules"].as_array().unwrap().iter().find(|r|r["rule"]=="require_test_evidence").unwrap()["evidence"]["state"].as_str().unwrap().to_owned();
    assert_eq!(test_state(&agent_evidence::assess(&store,&request).unwrap()),"INCOMPLETE");
    runtime.execute("INSERT INTO cov_assertions VALUES ('run',?1,0,'contract',1)",[&map]).unwrap();
    let report=agent_evidence::assess(&store,&request).unwrap();
    assert_eq!(test_state(&report),"DECLARED_ALL_OBSERVED");
    assert_eq!(report["compliance"],"NOT_VERIFIED");
    runtime.execute("UPDATE cov_sites SET line=31 WHERE map_id=?1",[&map]).unwrap();
    assert_eq!(test_state(&agent_evidence::assess(&store,&request).unwrap()),"INCOMPLETE");
    runtime.execute("UPDATE cov_sites SET line=32 WHERE map_id=?1",[&map]).unwrap();
    runtime.execute("UPDATE cov_runs SET lost_events='1' WHERE run_id='run'",[]).unwrap();
    assert_eq!(test_state(&agent_evidence::assess(&store,&request).unwrap()),"INCOMPLETE");
    runtime.execute("UPDATE cov_maps SET target='other' WHERE map_id=?1",[&map]).unwrap();
    assert!(agent_evidence::assess(&store,&request).is_err());
    assert!(store.conn.is_autocommit());
    drop(store);drop(runtime);std::fs::remove_file(root).unwrap();
}
