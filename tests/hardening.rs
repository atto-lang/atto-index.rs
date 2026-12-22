//! Regression checks for host-boundary hardening (CLI/IO/argument limits).
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
        "atto-hardening-{label}-{}-{}",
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

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn status_root_resolves_default_database_relative_to_root() {
    let t = temp("status-root");
    let root = t.0.join("workspace");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::copy(fixture("src/pay.atto"), root.join("src/pay.atto")).unwrap();
    let db = root.join(".atto/index/static.sqlite");
    let out = bin()
        .args([
            "ingest",
            fixture("pay.jsonl").to_str().unwrap(),
            "--source",
            root.join("src/pay.atto").to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));

    // Current directory has no .atto index; only ROOT does.
    let out = bin()
        .current_dir(&t.0)
        .args(["status", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["counts"]["functions"].as_i64().unwrap() >= 1, "{v}");
    assert_eq!(v["freshness"]["fresh"], true, "{v}");
}

#[test]
fn cli_rejects_invalid_jobs_and_unrecognized_serve_arguments() {
    let t = temp("cli-flags");
    let db = t.0.join("index.sqlite");
    let out = bin()
        .args([
            "update",
            t.0.to_str().unwrap(),
            "--jobs",
            "0",
            "--db",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--jobs"), "{}", stderr(&out));
    assert!(
        !db.exists(),
        "invalid arguments must fail before opening the index"
    );

    let db = t.0.join("mcp.sqlite");
    atto_index::store::Store::open(&db).unwrap();
    for args in [
        vec!["serve", "--mcp", "--db", db.to_str().unwrap(), "--bogus"],
        vec!["serve", "--mcp", "--db", db.to_str().unwrap(), "--mcp"],
        vec![
            "serve",
            "--mcp",
            "--db",
            db.to_str().unwrap(),
            "--attach",
            "bogus",
        ],
        vec!["status", "--db", db.to_str().unwrap(), "--attach", "bogus"],
        vec!["status", "--db", db.to_str().unwrap(), "extra"],
    ] {
        let out = bin().args(&args).stdin(Stdio::null()).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
    }
}

#[test]
fn parity_inputs_are_size_bounded() {
    let t = temp("parity-budget");
    let left = t.0.join("left.jsonl");
    let right = t.0.join("right.jsonl");
    let source = t.0.join("SOURCE.atto");
    std::fs::write(&left, "{}\n").unwrap();
    std::fs::write(&right, "{}\n").unwrap();
    let file = std::fs::File::create(&source).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    drop(file);
    let out = bin()
        .args([
            "parity-source",
            left.to_str().unwrap(),
            right.to_str().unwrap(),
            source.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("budget"), "{}", stderr(&out));
}

#[test]
fn ingest_rejects_unbounded_or_non_regular_inputs() {
    let t = temp("ingest-input");
    let db = t.0.join("index.sqlite");
    // A directory is not a regular facts file, and the DB is left empty.
    let out = bin()
        .args([
            "ingest",
            t.0.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    if db.exists() {
        let store = atto_index::store::Store::open_readonly(&db).unwrap();
        assert_eq!(store.generation().unwrap(), 0);
    }

    // Oversized `--source` input is rejected before any fact is ingested.
    let big = t.0.join("big.atto");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(16 * 1024 * 1024 + 1).unwrap();
    drop(f);
    let db2 = t.0.join("index2.sqlite");
    let out = bin()
        .args([
            "ingest",
            fixture("pay.jsonl").to_str().unwrap(),
            "--source",
            big.to_str().unwrap(),
            "--db",
            db2.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("budget"), "{}", stderr(&out));
    if db2.exists() {
        let store = atto_index::store::Store::open_readonly(&db2).unwrap();
        assert_eq!(store.generation().unwrap(), 0);
    }
}
