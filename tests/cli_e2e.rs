//! End-to-end coverage for the `atto-index` CLI binary: every command is
//! exercised as a real subprocess against a fixture store ingested from
//! `tests/fixtures/pay.jsonl`, checking exit codes, stdout JSON shapes and
//! stderr error messages.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(label: &str) -> Temp {
    let dir = std::env::temp_dir().join(format!(
        "atto-cli-e2e-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_atto-index"))
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A fresh database with the pay.jsonl fixture unit ingested.
fn ingested(label: &str) -> (Temp, PathBuf) {
    let t = temp(label);
    let db = t.0.join("index.sqlite");
    let src = t.0.join("pay.atto");
    std::fs::copy(fixture("src/pay.atto"), &src).unwrap();
    let out = bin()
        .args([
            "ingest",
            fixture("pay.jsonl").to_str().unwrap(),
            "--source",
            src.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "ingest failed: {}", stderr(&out));
    (t, db)
}

fn run(db: &Path, args: &[&str]) -> Output {
    bin()
        .args(args)
        .arg("--db")
        .arg(db)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn run_ok(db: &Path, args: &[&str]) -> Value {
    let out = run(db, args);
    assert!(
        out.status.success(),
        "{args:?} failed: {}\nstdout: {}",
        stderr(&out),
        stdout(&out)
    );
    serde_json::from_str(&stdout(&out)).unwrap_or_else(|e| panic!("{args:?} bad json: {e}"))
}

fn run_code(db: &Path, args: &[&str]) -> (i32, String, String) {
    let out = run(db, args);
    (out.status.code().unwrap(), stdout(&out), stderr(&out))
}

// ----------------------------------------------------------------------
// help / usage / errors
// ----------------------------------------------------------------------

#[test]
fn no_args_prints_usage_and_exits_zero() {
    let t = temp("noargs");
    let out = bin().output().unwrap();
    assert!(out.status.success());
    assert_eq!(stderr(&out), "");
    let text = stdout(&out);
    assert!(text.starts_with("atto-index: incremental, compiler-native semantic index"));
    assert!(text.contains("USAGE"));
    drop(t);
}

#[test]
fn help_flag_prints_usage_and_exits_zero() {
    let t = temp("help");
    let out = bin().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(stdout(&out).starts_with("atto-index: incremental"));
    drop(t);
}

#[test]
fn missing_arg_reports_command_and_usage_on_stderr() {
    let (t, db) = ingested("missing");
    let (code, out, err) = run_code(&db, &["describe"]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "stdout should be empty, got: {out}");
    assert!(err.starts_with("atto-index: describe: missing TARGET"));
    assert!(err.contains("USAGE"));
    drop(t);
}

#[test]
fn unknown_command_is_an_error() {
    let (t, db) = ingested("unknown");
    let (code, _, err) = run_code(&db, &["frobnicate"]);
    assert_eq!(code, 1);
    assert!(err.starts_with("atto-index: unknown command 'frobnicate'"), "got: {err}");
    drop(t);
}

// ----------------------------------------------------------------------
// status
// ----------------------------------------------------------------------

#[test]
fn status_reports_fixture_counts_and_snapshot() {
    let (t, db) = ingested("status");
    let v = run_ok(&db, &["status"]);
    let counts = v["counts"].as_object().unwrap();
    for (table, want) in [
        ("functions", 5),
        ("calls", 5),
        ("guards", 4),
        ("bindings", 12),
        ("flows", 23),
        ("refs", 26),
        ("partial_functions", 0),
    ] {
        assert_eq!(counts[table].as_u64(), Some(want), "{table} count");
    }
    let snap = v["snapshot"].as_object().unwrap();
    assert_eq!(snap["units"].as_u64(), Some(1));
    assert_eq!(snap["rejected_units"].as_u64(), Some(0));
    assert_eq!(v["rejected_units"], Value::Array(vec![]));
    let compilers = v["compilers"].as_array().unwrap();
    assert!(compilers.iter().all(|c| c.is_string()));
    drop(t);
}

// ----------------------------------------------------------------------
// describe / resolve
// ----------------------------------------------------------------------

#[test]
fn describe_returns_function_detail() {
    let (t, db) = ingested("describe");
    let v = run_ok(&db, &["describe", "calculate_tax"]);
    assert_eq!(v["kind"], "function");
    assert_eq!(v["key"], "src/pay.atto::calculate_tax/1");
    assert_eq!(v["qname"], "calculate_tax");
    assert_eq!(v["arity"], 1);
    let callers = v["callers"].as_array().unwrap();
    assert_eq!(callers.len(), 1);
    assert_eq!(callers[0]["caller"], "src/pay.atto::process/1");
    assert_eq!(callers[0]["qname"], "process");
    assert_eq!(callers[0]["call_kind"], "call");
    assert!(v["source"].is_array());
    drop(t);
}

#[test]
fn describe_entry_point_main() {
    let (t, db) = ingested("describe-main");
    let v = run_ok(&db, &["describe", "main"]);
    assert_eq!(v["key"], "src/pay.atto::main/0");
    assert_eq!(v["params"], Value::Array(vec![]));
    drop(t);
}

#[test]
fn describe_missing_target_errors() {
    let (t, db) = ingested("describe-missing");
    let (code, out, err) = run_code(&db, &["describe", "ghost"]);
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(err.starts_with("atto-index: no indexed entity matches"), "got: {err}");
    drop(t);
}

#[test]
fn resolve_lists_matches_with_limit() {
    let (t, db) = ingested("resolve");
    let v = run_ok(&db, &["resolve", "charge"]);
    let matches = v["matches"].as_array().unwrap();
    assert!(!matches.is_empty());
    let keys: Vec<&str> = matches.iter().map(|m| m["key"].as_str().unwrap()).collect();
    assert!(keys.contains(&"src/pay.atto::charge/2"), "{keys:?}");
    assert_eq!(v["total"].as_u64(), Some(matches.len() as u64));
    assert!(v["truncated"].is_boolean());
    drop(t);
}

// ----------------------------------------------------------------------
// callers / callees
// ----------------------------------------------------------------------

#[test]
fn callers_tree_from_main() {
    let (t, db) = ingested("callers");
    let v = run_ok(&db, &["callers", "main"]);
    assert_eq!(v["root"], "main");
    assert_eq!(v["root_key"], "src/pay.atto::main/0");
    assert_eq!(v["direction"], "callers");
    // main is the entry point: nothing calls it.
    assert_eq!(v["edges"], Value::Array(vec![]));
    drop(t);
}

#[test]
fn callees_tree_from_process() {
    let (t, db) = ingested("callees");
    let v = run_ok(&db, &["callees", "process"]);
    assert_eq!(v["direction"], "callees");
    assert_eq!(v["root_key"], "src/pay.atto::process/1");
    let edges = v["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 2);
    let mut tos: Vec<&str> = edges.iter().map(|e| e["to"].as_str().unwrap()).collect();
    tos.sort();
    assert_eq!(tos, ["apply_discount", "calculate_tax"]);
    drop(t);
}

#[test]
fn callers_respects_positional_depth() {
    let (t, db) = ingested("depth");
    let deep = run_ok(&db, &["callers", "process", "3"]);
    assert_eq!(deep["truncated"], false);
    // process is called by charge, which is called by main: 2 transitive edges.
    assert_eq!(deep["edges"].as_array().unwrap().len(), 2);
    // A shallow depth query keeps only the direct edge.
    let one = run_ok(&db, &["callers", "process", "1"]);
    assert_eq!(one["edges"].as_array().unwrap().len(), 1);
    drop(t);
}

// ----------------------------------------------------------------------
// sql / refs / impact / changes
// ----------------------------------------------------------------------

#[test]
fn sql_select_returns_rows() {
    let (t, db) = ingested("sql");
    let v = run_ok(&db, &["sql", "SELECT qname, arity FROM functions ORDER BY qname"]);
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["qname"], "apply_discount");
    assert_eq!(rows[0]["arity"], 1);
    assert_eq!(v["columns"], serde_json::json!(["qname", "arity"]));
    assert_eq!(v["truncated"], false);
    drop(t);
}

#[test]
fn sql_rejects_non_select() {
    let (t, db) = ingested("sql-write");
    let (code, _, err) = run_code(&db, &["sql", "DELETE FROM functions"]);
    assert_eq!(code, 1);
    assert!(err.contains("only SELECT / WITH queries are allowed"), "got: {err}");
    drop(t);
}

#[test]
fn refs_lists_references_to_a_binding() {
    let (t, db) = ingested("refs");
    let v = run_ok(&db, &["refs", "total"]);
    let items = v["references"].as_array().unwrap();
    assert!(!items.is_empty(), "expected refs for total: {v}");
    assert_eq!(v["total"].as_u64().unwrap() as usize, items.len());
    assert_eq!(v["target"]["kind"], "binding");
    assert_eq!(v["target"]["key"], "src/pay.atto::process/1#total@0");
    drop(t);
}

#[test]
fn impact_lists_affected_functions() {
    let (t, db) = ingested("impact");
    let v = run_ok(&db, &["impact", "calculate_tax"]);
    // Affected functions are reported as labels of the callers upstream of
    // the target (the target itself is excluded).
    let fns = v["affected_functions"].as_array().unwrap();
    let labels: Vec<&str> = fns.iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(labels, ["charge", "main", "process"]);
    assert_eq!(v["callers"].as_array().unwrap().len(), 3);
    drop(t);
}

#[test]
fn effects_reports_function_effects() {
    let (t, db) = ingested("effects");
    let v = run_ok(&db, &["effects", "calculate_tax"]);
    assert_eq!(v["function"], "calculate_tax");
    assert!(v["direct"].is_array());
    assert!(v["note"].is_string());
    // An unknown target is a clean error, not a crash.
    let (code, _, err) = run_code(&db, &["effects", "ghost"]);
    assert_eq!(code, 1);
    assert!(err.contains("no indexed entity matches 'ghost'"), "got: {err}");
    drop(t);
}

// ----------------------------------------------------------------------
// aql / aql-preview / coverage-manifest
// ----------------------------------------------------------------------

#[test]
fn aql_dispatches_to_typed_tools() {
    let (t, db) = ingested("aql");
    let v = run_ok(
        &db,
        &["aql", "call atto_index_resolve\ntarget = \"charge\""],
    );
    assert_eq!(v["total"].as_u64(), Some(1));
    assert_eq!(v["matches"][0]["key"], "src/pay.atto::charge/2");
    // A wrong argument type is rejected with a typed error.
    let (code, _, err) = run_code(&db, &["aql", "call atto_index_resolve\ntarget = 5"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("invalid AQL argument type or range"),
        "got: {err}"
    );
    // A tool outside the AQL registry is refused.
    let (code, _, err) = run_code(&db, &["aql", "call atto_index_status"]);
    assert_eq!(code, 1);
    assert!(err.contains("unknown or disabled AQL tool"), "got: {err}");
    // Malformed AQL is an error, not a crash.
    let (code, _, err) = run_code(&db, &["aql", "nonsense"]);
    assert_eq!(code, 1);
    assert!(err.contains("expected call NAME"), "got: {err}");
    drop(t);
}

#[test]
fn aql_preview_runs_named_web_query() {
    let (t, db) = ingested("preview");
    let v = run_ok(&db, &["aql-preview", "FROM index.manifest"]);
    assert_eq!(v["profile"], "atto-index-facts-v1");
    assert!(v["static_manifest_sha256"].as_str().unwrap().len() == 64);
    drop(t);
}

#[test]
fn aql_preview_unknown_dataset_errors() {
    let (t, db) = ingested("preview-bad");
    let (code, _, err) = run_code(&db, &["aql-preview", "FROM nope.thing"]);
    assert_eq!(code, 1);
    assert!(err.contains("unknown index dataset"), "got: {err}");
    drop(t);
}

#[test]
fn coverage_manifest_is_deterministic() {
    let (t, db) = ingested("manifest");
    let a = run_ok(&db, &["coverage-manifest"]);
    let b = run_ok(&db, &["coverage-manifest"]);
    assert_eq!(a, b);
    assert_eq!(a["profile"], "atto-index-facts-v1");
    assert_eq!(a["static_manifest_sha256"].as_str().unwrap().len(), 64);
    // The named web query reports the same manifest.
    let via_query = run_ok(&db, &["aql-preview", "FROM index.manifest"]);
    assert_eq!(via_query["static_manifest_sha256"], a["static_manifest_sha256"]);
    drop(t);
}

#[test]
fn site_pins_need_an_index_that_update_made() {
    let (t, db) = ingested("site-pins");
    // Ingested facts do not say how the compiler was called.
    let (code, out, err) = run_code(&db, &["site-pins", "src/pay.atto"]);
    assert!(code == 1 && out.trim().is_empty() && err.contains("run update"), "got: {err}");
    let (code, _, err) = run_code(&db, &["site-pins"]);
    assert!(code == 1 && err.contains("at least one unit"), "got: {err}");
    drop(t);
}
