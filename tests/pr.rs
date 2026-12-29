//! PR-scoped analysis on a real git history. The e2e case needs a compiler
//! with `--index` (ATTOC env var, atto-lang/atto-source.rs#892); without it
//! the test reports SKIP.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn sh(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .current_dir(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn repo() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("atto-index-pr-repo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let pay = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/src/pay.atto"),
    )
    .unwrap();
    std::fs::write(dir.join("src/pay.atto"), &pay).unwrap();
    std::fs::write(
        dir.join("src/other.atto"),
        "fnc limit(): int {\n  return 10;\n}\n\nfnc main(): int {\n  return limit();\n}\n",
    )
    .unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    sh(
        &dir,
        &[
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "user.name=t",
            "add",
            "-A",
        ],
    );
    sh(
        &dir,
        &[
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "mb",
        ],
    );
    // PR head: adds a caller of apply_discount/1 (new hunk) and edits limit().
    sh(&dir, &["checkout", "-qb", "feature"]);
    std::fs::write(
        dir.join("src/pay.atto"),
        format!("{pay}\nfnc quote(int v): int {{\n  return apply_discount(v);\n}}\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("src/other.atto"),
        "fnc limit(): int {\n  return 20;\n}\n\nfnc main(): int {\n  return limit();\n}\n",
    )
    .unwrap();
    sh(
        &dir,
        &[
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qam",
            "head",
        ],
    );
    // Base moves: apply_discount gains a parameter; limit() edited differently.
    sh(&dir, &["checkout", "-q", "main"]);
    let resig = pay.replace("fnc apply_discount(int value): int {\n  if value > 100 {\n    return value - 5;",
        "fnc apply_discount(int value, int off): int {\n  if value > 100 {\n    return value - off;")
        .replace("payable = apply_discount(payable);", "payable = apply_discount(payable, 5);");
    assert_ne!(resig, pay);
    std::fs::write(dir.join("src/pay.atto"), resig).unwrap();
    std::fs::write(
        dir.join("src/other.atto"),
        "fnc limit(): int {\n  return 30;\n}\n\nfnc main(): int {\n  return limit();\n}\n",
    )
    .unwrap();
    sh(
        &dir,
        &[
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qam",
            "base",
        ],
    );
    dir
}

#[test]
fn pr_report_finds_textual_and_semantic_conflicts() {
    let Some(attoc) = std::env::var_os("ATTOC") else {
        eprintln!("SKIP: set ATTOC to an attoc with --index");
        return;
    };
    let dir = repo();
    let opts = atto_index::pr::PrOptions {
        repo: dir.clone(),
        base: "main".into(),
        head: "feature".into(),
        attoc: PathBuf::from(attoc),
        cache: dir.join(".cache"),
        runtime: None,
        impact_depth: 3,
    };
    let r = atto_index::pr::analyze(&opts).unwrap();
    // git merges pay.atto cleanly, but the result would not compile:
    let sem = r["semantic_conflicts"].as_array().unwrap();
    assert!(
        sem.iter()
            .any(|s| s["kind"] == "call_to_removed_or_resignatured"
                && s["caller"] == "src/pay.atto::quote/1"
                && s["callee"] == "src/pay.atto::apply_discount/1"),
        "{r:#}"
    );
    assert!(
        sem.iter()
            .any(|s| s["kind"] == "both_sides_changed" && s["fn"] == "src/other.atto::limit/0"),
        "{r:#}"
    );
    let tc = &r["textual_conflicts"][0];
    assert_eq!(tc["file"], "src/other.atto");
    assert_eq!(tc["head_changed"][0], "src/other.atto::limit/0");
    assert_eq!(
        r["base_changes"]["signature_changed"][0]["to"],
        "src/pay.atto::apply_discount/2"
    );
    assert!(r["impact"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["fn"] == "src/other.atto::limit/0"
            && i["callers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["from"] == "main")));
    // Second run is served from the blob cache: same answer.
    let again = atto_index::pr::analyze(&opts).unwrap();
    assert_eq!(again["semantic_conflicts"], r["semantic_conflicts"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pr_tool_is_hidden_unless_allowed() {
    for (allow, expect) in [(false, false), (true, true)] {
        let db = std::env::temp_dir().join(format!(
            "atto-index-prtool-{}-{allow}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db);
        atto_index::store::Store::open(&db).unwrap();
        let mut args = vec![
            "serve",
            "--mcp",
            "--db",
            db.to_str().unwrap(),
            "--root",
            ".",
        ];
        if allow {
            args.push("--allow-pr");
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_atto-index"))
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        for m in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        ] {
            writeln!(stdin, "{m}").unwrap();
        }
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        line.clear();
        out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        let has = v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "atto_index_pr");
        assert_eq!(has, expect, "allow={allow}");
        drop(stdin);
        child.wait().unwrap();
        let _ = std::fs::remove_file(&db);
    }
}
