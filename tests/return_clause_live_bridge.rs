//! Opt-in cross-repository execution against an independently supplied native
//! attoc binary. No checkout, download, secret, source mirror or fixture fallback.
//! This is a compatibility test, not authenticated build/merge evidence.
use atto_index::agent_profile::inspect_return_clauses_json;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "atto-return-bridge-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn sha(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }
fn binary_sha(path: &Path) -> String {
    let mut file = File::open(path).expect("open independently supplied compiler binary");
    let mut hasher = Sha256::new();
    let mut chunk = [0u8; 65536];
    loop {
        let count = file.read(&mut chunk).unwrap();
        if count == 0 { break; }
        hasher.update(&chunk[..count]);
    }
    format!("{:x}", hasher.finalize())
}
fn env_required(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("missing required {key}; no fixture fallback"))
}

#[test]
#[ignore = "requires independently provisioned native attoc and expected binary/source identities"]
fn actual_compiler_return_report_roundtrips_through_index_cli_and_mcp() {
    let compiler = fs::canonicalize(env_required("ATTO_RETURN_TEST_ATTOC")).unwrap();
    let revision = env_required("ATTO_RETURN_TEST_COMPILER_SHA");
    let expected_binary = env_required("ATTO_RETURN_TEST_BINARY_SHA256");
    assert!([40, 64].contains(&revision.len()) && revision.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(binary_sha(&compiler), expected_binary, "wrong supplied compiler binary");
    let fixture = Fixture::new();
    let path = fixture.0.join("main.atto");
    let source = "/* é */ fnc truth(): infer { return true; }\r\npub fnc main() -> int { return 42; }";
    let source_hash = sha(source.as_bytes());
    // These identify this synthetic test configuration and input, not a production workspace.
    let config = sha(b"atto-return-bridge-test-v1:closed-scalar-default");
    let snapshot = sha(format!("atto-return-bridge-test-v1:{source_hash}").as_bytes());
    let expected = json!({
        "unit":"main.atto","source_sha256":source_hash,"compiler":"atto-rs",
        "compiler_git_sha":revision,"config_sha256":config,"snapshot_sha256":snapshot
    });
    fs::write(&path, source).unwrap();
    let invoke = || Command::new(&compiler)
        .arg("--return-clause-report").arg(&path)
        .args(["main.atto", revision.as_str(), config.as_str(), snapshot.as_str()])
        .current_dir(&fixture.0).output().expect("execute real attoc");
    let produced = invoke();
    assert!(produced.status.success(), "{}", String::from_utf8_lossy(&produced.stderr));
    assert!(produced.stderr.is_empty());
    let repeat = invoke();
    assert!(repeat.status.success());
    assert_eq!(produced.stdout, repeat.stdout, "non-deterministic report");

    // Embed raw stdout without first parsing to Value: duplicate JSON keys
    // must be rejected by the actual strict inspector, never collapsed.
    let raw = std::str::from_utf8(&produced.stdout).unwrap().trim();
    let request = format!(r#"{{"expected":{expected},"source":{},"report":{raw}}}"#, json!(source));
    let checked = inspect_return_clauses_json(&request).unwrap();
    let request_value: Value = serde_json::from_str(&request).unwrap();
    let facts = request_value["report"]["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 2);
    for (name, marker, body, spelling, declared, resolved) in [
        ("7472757468", ": infer", "{ return true; }", "named-infer-colon", Value::Null, "type:bool"),
        ("6d61696e", "-> int", "{ return 42; }", "named-arrow", json!("type:int"), "type:int"),
    ] {
        let owner = format!("unit:6d61696e2e6174746f/fn/{name}");
        let fact = facts.iter().find(|f| f["owner_id"].as_str() == Some(owner.as_str())).unwrap();
        let start = source.find(marker).unwrap();
        let bs = source.find(body).unwrap();
        assert_eq!(fact["clause_span"], json!({"start":start,"end":start+marker.len()}));
        assert_eq!(fact["body_span"], json!({"start":bs,"end":bs+body.len()}));
        assert_eq!(fact["spelling"], spelling);
        assert_eq!(fact["declared_type_id"], declared);
        assert_eq!(fact["resolved_type_id"], resolved);
        assert_eq!(fact["return_destination"], "CALLABLE_RETURN");
    }
    let index = env!("CARGO_BIN_EXE_atto-index");
    let cli = Command::new(index).arg("agent-return-clauses").arg(&request)
        .current_dir(&fixture.0).output().unwrap();
    assert!(cli.status.success(), "{}", String::from_utf8_lossy(&cli.stderr));
    assert_eq!(serde_json::from_slice::<Value>(&cli.stdout).unwrap(), checked);
    assert_eq!(checked["fact_count"], 2);
    assert_eq!(checked["compliance"], "NOT_VERIFIED");
    for key in ["producer_authenticated", "can_apply_edits", "can_skip_tests", "merge_eligible"] {
        assert_eq!(checked[key], false);
    }
    let mut stale = request_value.clone();
    stale["source"] = json!("changed");
    let mut cross_unit = request_value.clone();
    cross_unit["report"]["facts"][0]["owner_id"] = json!("unit:6f74686572/fn/7472757468");
    for bad in [&stale, &cross_unit] {
        let output = Command::new(index).arg("agent-return-clauses").arg(bad.to_string())
            .current_dir(&fixture.0).output().unwrap();
        assert!(!output.status.success());
    }
    let missing = fixture.0.join("missing");
    let mut server = Command::new(index)
        .args(["serve", "--mcp", "--auto-refresh", "--root"]).arg(&missing)
        .arg("--db").arg(missing.join("index.sqlite"))
        .arg("--attoc").arg(missing.join("compiler"))
        .current_dir(&fixture.0)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().unwrap();
    {
        let mut stdin = server.stdin.take().unwrap();
        for (id, args) in [(1, &request_value), (2, &stale), (3, &cross_unit), (4, &request_value)] {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{"name":"atto_index_agent_return_clauses","arguments":args}})).unwrap();
        }
    }
    let output = server.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let replies: Vec<Value> = std::str::from_utf8(&output.stdout).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(replies.len(), 4);
    for (i, reply) in replies.iter().enumerate() {
        assert_eq!(reply["id"], i + 1);
        assert_eq!(reply["result"]["isError"], i == 1 || i == 2);
        if i == 0 || i == 3 { assert_eq!(reply["result"]["structuredContent"], checked); }
    }
    assert!(!missing.exists(), "inspection created a database or refreshed workspace");
    fs::write(&path, "pub fnc main(): int { return true; }").unwrap();
    let rejected = invoke();
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty(), "rejected source emitted an accepted report");
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1, "unexpected workspace artifact");
    assert_eq!(binary_sha(&compiler), expected_binary, "compiler binary changed during test");
}
