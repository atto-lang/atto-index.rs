use atto_index::{facts, ingest::{apply_refresh, PreparedUnit}, mcp, store::Store};
use serde_json::{json, Value};

fn unit(name: &str) -> PreparedUnit {
    let unit = facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}.jsonl")).unwrap()).unwrap();
    let source = std::fs::read_to_string(format!("tests/fixtures/src/{name}.atto")).unwrap();
    PreparedUnit { size: source.len() as i64, mtime_ns: 1, unit, source }
}

#[test]
fn queries_answer_over_real_facts_and_rows_follow_their_unit() {
    let mut s = Store::open_memory().unwrap();
    apply_refresh(&mut s, 0, &[unit("pay"), unit("actors")], &[]).unwrap();
    let ask = |s: &Store, tool: &str, a: Value| mcp::call_tool(s, None, &format!("atto_index_{tool}"), &a).unwrap();

    let v = ask(&s, "search", json!({"query": "apply_discount(payable)"}));
    assert_eq!((v["matching_lines"].as_i64(), v["matches"][0]["in"].as_str()), (Some(1), Some("process")));
    assert_eq!(v["narrowed_by_index"], true);
    let v = ask(&s, "search", json!({"query": "discount", "mode": "symbol"}));
    assert_eq!(v["matches"][0]["symbol"], "apply_discount");
    let v = ask(&s, "search", json!({"query": "(int, int) -> int", "mode": "signature"}));
    assert_eq!(v["matches"][0]["symbol"], "charge");
    assert_eq!(ask(&s, "outline", json!({"path": "src/pay.atto"}))["outline"].as_array().unwrap().len(), 5);
    assert!(ask(&s, "map", json!({}))["shown"].as_u64().unwrap() > 0);
    let v = ask(&s, "relations", json!({"relation": "calls", "target": "process"}));
    assert_eq!((v["edges"][0]["from"].as_str(), v["edges"][0]["basis"].as_str()), (Some("charge/2"), Some("compiler")));
    let v = ask(&s, "relations", json!({"relation": "messages", "target": "int"}));
    assert!(v["edges"].as_array().unwrap().iter().any(|e| e["role"] == "sender"), "{v}");
    let v = ask(&s, "locate", json!({"text": "at src/pay.atto:15:3\nat src/pay.atto:26:13"}));
    assert_eq!(v["links"][0]["link"], "called_by_next", "{v}");
    let v = ask(&s, "brief", json!({"task": "add a coupon to the discount"}));
    assert_eq!(v["words_not_found"], json!(["coupon"]));
    let v = ask(&s, "what_if", json!({"target": "process", "change": "suspend"}));
    assert_eq!(v["must_change_total"], 2, "{v}");

    apply_refresh(&mut s, 1, &[], &["src/pay.atto".into()]).unwrap();
    assert_eq!(ask(&s, "search", json!({"query": "apply_discount"}))["matching_lines"], 0);
    assert!(ask(&s, "search", json!({"query": "discount", "mode": "symbol"}))["matches"].as_array().unwrap().is_empty());
}

#[test]
fn about_gathers_one_declaration_and_keeps_test_users_apart() {
    let mut s = Store::open_memory().unwrap();
    apply_refresh(&mut s, 0, &[unit("pay"), unit("actors")], &[]).unwrap();
    let v = mcp::call_tool(&s, None, "atto_index_about", &json!({"target": "process"})).unwrap();
    assert_eq!(v["target"]["kind"], "function", "{v}");
    assert_eq!((v["used_by"]["total"].as_i64(), v["tests"]["total"].as_i64()), (Some(1), Some(0)), "{v}");
    assert_eq!(v["used_by"]["shown"][0]["from"], "charge/2");
    assert!(v["calls"]["total"].as_i64().unwrap() > 0);
    assert_eq!(v["effects"]["known"], true);
    assert!(v["signals"]["known"].is_boolean());
    assert!(v["reached_from"]["search_complete"].as_bool().unwrap());
    assert!(mcp::call_tool(&s, None, "atto_index_about", &json!({"target": "nope"})).is_err());
}

fn git(dir: &std::path::Path, date: &str, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn history_dates_a_declaration_from_its_merge_and_follows_renames() {
    let dir = std::env::temp_dir().join(format!("atto-index-introduced-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let write = |name: &str, body: &str| std::fs::write(dir.join(name), body).unwrap();
    let (d1, d2, d3, d4, d5) = ("2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z", "2026-01-03T00:00:00Z", "2026-01-04T00:00:00Z", "2026-01-05T00:00:00Z");
    git(&dir, d1, &["init", "-q", "-b", "main"]);
    // A use of the name comes first; it is not the declaration.
    write("src/a.ores", "pub fnc main(): int { return take(1); }\n");
    git(&dir, d1, &["add", "."]);
    git(&dir, d1, &["commit", "-qm", "start"]);
    git(&dir, d2, &["checkout", "-qb", "work"]);
    write("src/a.ores", "pub fnc main(): int { return take(1); }\nfnc take(int n): int { return n; }\n");
    git(&dir, d2, &["commit", "-qam", "write take"]);
    git(&dir, d3, &["checkout", "-q", "main"]);
    git(&dir, d3, &["merge", "-q", "--no-ff", "-m", "Merge pull request #7 from x/work", "work"]);
    git(&dir, d4, &["mv", "src/a.ores", "src/a.atto"]);
    git(&dir, d4, &["commit", "-qm", "rename (#8)"]);
    write("src/a.atto", "pub fnc main(): int { return take(1); }\nfnc take(int n): int { return n + 1; }\n");
    git(&dir, d5, &["commit", "-qam", "change take (#9)"]);

    let v = atto_index::introduced::introduced(&dir, "src/a.atto", "take", "function").unwrap();
    assert_eq!((v["branch"].as_str(), v["on_main"].as_bool()), (Some("main"), Some(true)), "{v}");
    assert_eq!((v["first_on_main"]["pull_request"].as_u64(), v["first_on_main"]["file"].as_str()), (Some(7), Some("src/a.ores")), "{v}");
    assert_eq!(v["written_in"]["subject"], "write take", "{v}");
    assert_eq!(v["last_changed"]["pull_request"], 9, "{v}");
    let v = atto_index::introduced::introduced(&dir, "src/a.atto", "absent", "function").unwrap();
    assert_eq!((v["on_main"].as_bool(), v["first_on_main"].is_null()), (Some(false), true));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file the compiler refused: no facts, only its diagnostic and its source.
fn refused(path: &str, source: &str) -> PreparedUnit {
    let header = json!({"kind":"unit","schema":"atto-index-facts-v1","unit":path,"source_sha256":sha256(source),"compiler":"t","compiler_version":"1",
        "compiler_git_sha":null,"outcome":"rejected","diagnostic":{"code":"E_MOVED","message":"`box` was moved","line":2,"col":5},"precision":"start-pos","lines":3});
    PreparedUnit { size: source.len() as i64, mtime_ns: 1, unit: facts::parse(&format!("{header}\n")).unwrap(), source: source.into() }
}

#[test]
fn a_refused_file_is_named_with_its_diagnostic() {
    let mut s = Store::open_memory().unwrap();
    let broken = refused("src/broken.atto", "fnc helper(): int {\n  return process(1, 2);\n}\n");
    apply_refresh(&mut s, 0, &[unit("pay"), broken], &[]).unwrap();
    let ask = |tool: &str, a: Value| mcp::call_tool(&s, None, &format!("atto_index_{tool}"), &a);

    for (tool, target) in [("callers", "helper"), ("callees", "helper"), ("impact", "helper"), ("context", "helper"), ("effects", "helper"), ("callers", "src/broken.atto:2")] {
        let e = ask(tool, json!({"target": target})).unwrap_err();
        assert!(e.contains("src/broken.atto") && e.contains("E_MOVED at line 2: `box` was moved"), "{tool} {target}: {e}");
    }
    assert_eq!(ask("callers", json!({"target": "nope"})).unwrap_err(), "no indexed entity matches 'nope'");

    // The call in the refused file is missing from the graph; say so.
    let missing = json!([{"at": "src/broken.atto:2", "code": "E_MOVED"}]);
    assert_eq!(ask("callers", json!({"target": "process"})).unwrap()["rejected_files_calling_this_name"], missing);
    assert_eq!(ask("impact", json!({"target": "process"})).unwrap()["rejected_files_calling_this_name"], missing);
    assert_eq!(ask("callers", json!({"target": "charge"})).unwrap()["rejected_files_calling_this_name"], json!([]));
}

#[test]
fn locate_reads_json_findings_like_text() {
    let mut s = Store::open_memory().unwrap();
    apply_refresh(&mut s, 0, &[unit("pay")], &[]).unwrap();
    let locate = |text: String| mcp::call_tool(&s, None, "atto_index_locate", &json!({"text": text})).unwrap();
    let plain = locate("src/pay.atto:15:3: E_BORROW a loan\nsrc/pay.atto:26:13: E_MOVED gone".into());
    assert_eq!(plain["frames"].as_array().unwrap().len(), 2, "{plain}");

    // The reference checker's report, and the same report inside an MCP answer.
    let report = json!({"schema":"atto-borrow-check-v1","files":[{"path":"src/pay.atto","findings":[
        {"code":"E_BORROW","severity":"error","line":15,"column":3,"message":"a loan"},
        {"path":"src/pay.atto","code":"E_MOVED","severity":"error","line":26,"column":13,"message":"gone"}]}],"summary":{"errors":2}});
    assert_eq!(locate(report.to_string()), plain);
    assert_eq!(locate(json!({"content":[{"type":"text","text":report.to_string()}],"isError":false}).to_string()), plain);
    // JSON without places, and broken JSON, are read as text.
    assert_eq!(locate(r#"{"at":"src/pay.atto:15:3"}"#.into())["frames"].as_array().unwrap().len(), 1);
    assert_eq!(locate("{ at src/pay.atto:15:3".into())["frames"].as_array().unwrap().len(), 1);
}

fn sha256(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect()
}
