//! Recording local runs end to end: real processes through the real command,
//! then the same queries MCP clients use.
#![cfg(unix)]

use atto_index::store::Store;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const APP: &str = r#"fnc fetch(String url): int {
  otel.log("svc", trace, span, "ERROR", "fetch failed for " + url);
  return 0;
}
fnc connect(): void {
  val token = env.get("API_TOKEN");
  val span = otel.start("svc", trace, "", "db.connect");
  stdio.println("connected as " + user);
}
fnc first(): void { stdio.println("cache warmed"); }
fnc second(): void { stdio.println("cache warmed"); }
fnc quiet(int x): int { return x; }
fnc check(int x): int { throw Error("negative amount " + x); }
fnc vague(String s): void { stdio.println(s); }
fnc finish(): void { stdio.println("all done here"); }
"#;

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Workspace {
        let dir = std::env::temp_dir().join(format!("atto-runs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let w = Workspace(dir);
        w.write(APP);
        w
    }
    fn write(&self, source: &str) {
        std::fs::write(self.0.join("src/app.atto"), source).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_atto-index"));
        c.args(args).current_dir(&self.0).env_remove("API_TOKEN").stdin(Stdio::null());
        c
    }
    fn sh_with(&self, flags: &[&str], script: &str) -> Output {
        self.command(&[&["run"], flags, &["--", "sh", "-c", script]].concat()).output().unwrap()
    }
    fn sh(&self, id: &str, script: &str) -> Output {
        self.sh_with(&["--run-id", id], script)
    }
    fn try_ask(&self, args: &[&str]) -> Result<Value, String> {
        let out = self.command(args).output().unwrap();
        match out.status.success() {
            true => Ok(serde_json::from_slice(&out.stdout).unwrap()),
            false => Err(String::from_utf8(out.stderr).unwrap()),
        }
    }
    fn ask(&self, args: &[&str]) -> Value {
        self.try_ask(args).unwrap()
    }
    fn db(&self) -> PathBuf {
        self.0.join(".atto/index/runs.sqlite")
    }
    fn sql<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        rusqlite::Connection::open(self.db()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn otel(signal: &str, rest: Value) -> String {
    let mut v = json!({"schema": "oreslang-otel.v1", "signal": signal, "timestamp_unix_ms": 1, "service": "svc", "ores_trace_id": "t-1"});
    v.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
    format!("echo '{v}'\n")
}

fn span(id: &str, parent: &str, name: &str, ms: i64, outcome: &str) -> String {
    otel("span", json!({"span_id": id, "parent_span_id": parent, "name": name, "duration_ns": ms * 1_000_000, "outcome": outcome, "http_status": 0}))
}

fn stored(dir: &Path) -> Vec<u8> {
    std::fs::read_dir(dir).unwrap().flat_map(|f| std::fs::read(f.unwrap().path()).unwrap()).collect()
}

#[test]
fn the_command_behaves_as_if_it_ran_alone() {
    let w = Workspace::new("alone");
    let script = r"printf 'no newline \377\000 at end'; printf 'to stderr\n' >&2; exit 7";
    let out = w.sh("a", script);
    let alone = Command::new("sh").args(["-c", script]).output().unwrap();
    assert_eq!(out.stdout, alone.stdout);
    assert_eq!(out.status.code(), Some(7));
    assert!(out.stderr.starts_with(b"to stderr\n"));

    assert_eq!(w.sh("b", "kill -9 $$").status.code(), Some(137));
    assert_eq!(w.ask(&["runs", "b"])["run"]["outcome"], "killed by a signal");
    assert_eq!(w.sh("c", "echo $ATTO_RUN_ID").stdout, b"c\n");
    // Not started at all: a code of its own, and nothing recorded.
    let out = w.command(&["run", "--", "/no/such/program"]).output().unwrap();
    assert_eq!(out.status.code(), Some(125));
    assert_eq!(w.sh("c", "true").status.code(), Some(125), "a run ID is used once");
    assert_eq!(w.ask(&["runs"])["total"], 3);
    for bad in [&["run"][..], &["run", "--"], &["run", "--bogus", "1", "--", "true"], &["run", "--max-mb", "0", "--", "true"], &["run", "--run-id", "latest", "--", "true"]] {
        assert!(!w.command(bad).status().unwrap().success(), "{bad:?}");
    }
}

#[test]
fn lines_are_tied_to_the_statements_that_printed_them() {
    let w = Workspace::new("lines");
    let script = ["echo 'connected as ann'; echo 'cache warmed'; echo 'something else 12'; echo 'something else 13'\n",
        &otel("log", json!({"span_id": "s-1", "severity": "ERROR", "body": "fetch failed for https://a.example/42"})),
        &otel("metric", json!({"name": "m", "kind": "counter", "unit": "1", "value": 1})),
        "echo '  at run (src/app.atto:13:4)' >&2; for i in 1 2 3 4 5 6 7 8; do echo \"connected as u$i\"; done; sleep 1; echo 'Error: negative amount -4' >&2; exit 1"].concat();
    assert_eq!(w.sh("a", &script).status.code(), Some(1));
    let run = w.ask(&["runs", "a"]);
    let find = |template: &str| run["messages"].as_array().unwrap().iter().find(|m| m["template"] == template).cloned().unwrap();

    let connected = find("connected as <*>");
    assert_eq!((&connected["function"], &connected["line"], &connected["count"]), (&json!("connect"), &json!(8), &json!(9)));
    let failed = &run["first_error"];
    assert_eq!((&failed["function"], &failed["severity"]), (&json!("fetch"), &json!(17)));
    // Two statements print this, so neither is claimed.
    let warmed = find("cache warmed");
    assert_eq!(warmed["match"], "unclear");
    assert_eq!(warmed["candidates"].as_array().unwrap().len(), 2);
    assert!(warmed.get("line").is_none() && warmed.get("function").is_none());
    assert_eq!(find("negative amount <*>")["match"], "part");
    let all = run["messages"].as_array().unwrap();
    assert!(all.iter().any(|m| m["match"] == "location" && m["unit"] == "src/app.atto" && m["line"] == 13));
    // Lines that differ only in numbers are one message.
    assert!(all.iter().any(|m| m["match"] == "none" && m["count"] == 2));
    assert_eq!(run["run"]["metric_records"], 1);
    assert_eq!(run["errors_total"], 2);
    assert_eq!(w.sql::<String>("SELECT trace_id||span_id FROM run_events_v1 WHERE trace_id IS NOT NULL"), "t-1s-1");
}

#[test]
fn printed_values_and_settings_are_never_stored() {
    let w = Workspace::new("secrets");
    let script = ["echo 'connected as SECRET1'; echo 'unmatched SECRET2'; echo 'Uncaught SECRET3 src/app.atto:2' >&2\n",
        &otel("log", json!({"span_id": "SECRET4 x", "severity": "INFO", "body": "SECRET5"})),
        &otel("span", json!({"span_id": "s", "parent_span_id": "", "name": "user SECRET6 91234567", "duration_ns": 1, "outcome": "SECRET7{}", "http_status": 0})),
        &otel("SECRET8", json!({}))].concat();
    let out = w.command(&["run", "--run-id", "a", "--", "sh", "-c", &script, "SECRET9", "--password=SECRET10", "--SECRET11", "-pSECRET12"]).env("API_TOKEN", "SECRET13").output().unwrap();
    assert!(out.status.success());
    let bytes = stored(&w.0.join(".atto/index"));
    let text = String::from_utf8_lossy(&bytes);
    // A flag's own name is kept; `--SECRET11` has digits, so it is not.
    for i in 1..=13 {
        assert!(!text.contains(&format!("SECRET{i}")), "SECRET{i}");
    }
    let run = w.ask(&["runs", "a"]);
    assert_eq!(run["run"]["arguments"], json!(["-c", "<*>", "<*>", "--password=<*>", "<*>", "<*>"]));
    assert_eq!(run["settings"], json!([{"name": "API_TOKEN", "set": true}]));
    use std::os::unix::fs::PermissionsExt;
    for f in ["runs.sqlite", "runs.key"] {
        assert_eq!(std::fs::metadata(w.0.join(".atto/index").join(f)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // Only on request, and only for lines with no statement.
    w.sh_with(&["--run-id", "b", "--keep-text"], "echo 'connected as SECRET1'; echo 'unmatched SECRET2'");
    let text = String::from_utf8_lossy(&stored(&w.0.join(".atto/index"))).into_owned();
    assert!(text.contains("unmatched SECRET2") && !text.contains("SECRET1"));
}

#[test]
fn a_function_is_seen_not_seen_or_unknowable() {
    let w = Workspace::new("function");
    w.sh("a", &["echo 'connected as ann'; echo 'cache warmed'\n", &span("1", "", "db.connect", 5, "ok")].concat());
    let answer = |f: &str| {
        let v = w.ask(&["run-function", f, "a"]);
        v["functions"][0]["answer"].as_str().unwrap().to_string()
    };
    for (function, expected) in [("connect", "seen"), ("finish", "not_seen"), ("first", "cant_tell"), ("quiet", "cant_tell"), ("check", "cant_tell"), ("vague", "cant_tell")] {
        assert_eq!(answer(function), expected, "{function}");
    }
    let seen = w.ask(&["run-function", "connect/0"]);
    assert_eq!((&seen["functions"][0]["log_lines"], &seen["functions"][0]["spans"]), (&json!(1), &json!(1)));
    assert!(w.try_ask(&["run-function", "nothing"]).unwrap_err().contains("no function 'nothing'"));
}

#[test]
fn a_failed_run_is_compared_with_the_last_good_one() {
    let w = Workspace::new("diff");
    // One command whose behaviour depends on a file, as real programs do.
    let run = |id: &str, body: &str, token: &str| {
        std::fs::write(w.0.join("body.sh"), body).unwrap();
        assert!(w.command(&["run", "--run-id", id, "--", "sh", "body.sh"]).env("API_TOKEN", token).status().is_ok());
    };
    assert!(w.try_ask(&["runs"]).unwrap_err().contains("no runs are recorded"));
    run("good", "echo 'connected as a'; echo 'all done here'", "one");
    assert!(w.try_ask(&["run-diff"]).unwrap_err().contains("no earlier successful run"));
    // The statement moves down a line; it is still the same message.
    w.write(&format!("// a new first line\n{APP}"));
    run("bad", "echo 'connected as b'; echo 'connected as c'; echo 'ERROR: disk full'; exit 1", "two");
    let d = w.ask(&["run-diff"]);
    assert_eq!((&d["verdict"], &d["before"]["run_id"], &d["after"]["run_id"]), (&json!("broke"), &json!("good"), &json!("bad")));
    assert_eq!((&d["new_errors"], &d["new_messages_total"], &d["same_command"]), (&json!(1), &json!(1), &json!(true)));
    assert_eq!(d["gone_messages"][0]["template"], "all done here");
    assert_eq!((&d["changed_counts"][0]["count_before"], &d["changed_counts"][0]["count"]), (&json!(1), &json!(2)));
    assert_eq!(d["changed_settings"], json!([{"name": "API_TOKEN", "change": "different value"}]));
    assert_eq!(d["changed_files"], json!([{"unit": "src/app.atto", "change": "changed"}]));

    run("same", "echo 'ERROR: disk full'; exit 1", "two");
    assert_eq!(w.ask(&["run-diff", "bad", "same"])["verdict"], "still failing the same way");
    run("other", "echo 'ERROR: disk slow'; exit 1", "two");
    assert_eq!(w.ask(&["run-diff", "same", "other"])["verdict"], "still failing, differently");
    run("fixed", "echo 'all done here'", "two");
    let d = w.ask(&["run-diff", "last-failed", "latest"]);
    assert_eq!((&d["verdict"], &d["errors_gone"]), (&json!("fixed"), &json!(1)));
    run("noisy", "echo 'ERROR: new trouble'", "two");
    assert_eq!(w.ask(&["run-diff", "other", "noisy"])["verdict"], "fixed, with new errors");
    assert!(w.try_ask(&["run-diff", "bad", "bad"]).unwrap_err().contains("with itself"));
    assert!(w.try_ask(&["runs", "nope"]).unwrap_err().contains("no run 'nope'"));
}

#[test]
fn time_and_retries_come_from_spans() {
    let w = Workspace::new("spans");
    let script = [span("a", "root", "db.connect", 10, "error"), span("b", "root", "db.connect", 20, "error"), span("c", "root", "db.connect", 30, "ok"),
        span("d", "root", "render", 5, "ok"), span("e", "root", "render", 5, "ok"), span("root", "", "request", 100, "ok")].concat();
    w.sh("a", &script);
    let run = w.ask(&["runs", "a"]);
    let time = run["time_by_span"].as_array().unwrap();
    assert_eq!((&time[0]["span"], &time[0]["own_ms"]), (&json!("db.connect"), &json!(60.0)));
    assert_eq!((&time[0]["failed"], &time[0]["longest_ms"], &time[0]["source"]["line"]), (&json!(2), &json!(30.0), &json!(7)));
    assert_eq!((&time[1]["span"], &time[1]["total_ms"], &time[1]["own_ms"]), (&json!("request"), &json!(100.0), &json!(30.0)));
    // Two renders that both worked are not a retry.
    assert_eq!(run["retries"], json!([{"span": "db.connect", "retries": 2, "still_failed": 0}]));
}

#[test]
fn a_killed_recorder_leaves_what_it_had() {
    let w = Workspace::new("killed");
    let mut child = w.command(&["run", "--run-id", "a", "--", "sh", "-c", "echo 'connected as ann'; echo $$ > pid; exec sleep 30"])
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    while w.try_ask(&["runs", "a"]).map_or(true, |r| r["messages_total"] != 1) {
        assert!(began.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(100));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let pid = std::fs::read_to_string(w.0.join("pid")).unwrap();
    Command::new("kill").arg(pid.trim()).status().unwrap();
    assert_eq!(w.ask(&["runs", "a"])["run"]["exit_code"], Value::Null);
    assert_eq!(w.ask(&["run-function", "finish"])["functions"][0]["answer"], "cant_tell");
    rusqlite::Connection::open(w.db()).unwrap().execute("UPDATE runs_v1 SET updated_unix_ms=updated_unix_ms-60000", []).unwrap();
    assert_eq!(w.ask(&["runs"])["runs"][0]["outcome"], "stopped before its ending was recorded");
}

#[test]
fn a_background_process_does_not_hold_the_recorder() {
    let w = Workspace::new("background");
    let mut child = w.command(&["run", "--run-id", "a", "--", "sh", "-c", "sleep 60 & echo $! > pid; echo 'all done here'"])
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    assert!(child.wait().unwrap().success());
    assert!(began.elapsed() < Duration::from_secs(40));
    Command::new("kill").arg(std::fs::read_to_string(w.0.join("pid")).unwrap().trim()).status().unwrap();
    assert_eq!(w.ask(&["runs", "a"])["run"]["outcome"], "passed");
}

#[test]
fn old_runs_are_dropped_but_the_last_good_one_stays() {
    let w = Workspace::new("prune");
    let flags = |id: &'static str| ["--run-id", id, "--keep-runs", "2"];
    let go = |id: &'static str, code: i32| {
        std::fs::write(w.0.join("code"), code.to_string()).unwrap();
        w.sh_with(&flags(id), "exit $(cat code)");
    };
    go("good", 0);
    w.write("fnc other(): void { stdio.println(\"something new\"); }\n");
    for id in ["f1", "f2", "f3", "f4"] {
        go(id, 1);
    }
    let left: Vec<String> = w.ask(&["runs"])["runs"].as_array().unwrap().iter().map(|r| r["run_id"].as_str().unwrap().into()).collect();
    assert_eq!(left, ["f4", "f3", "good"]);
    assert_eq!(w.sql::<i64>("SELECT count(*) FROM run_sources_v1"), 2);
    // A newer success replaces it, and its source goes with it.
    go("good2", 0);
    go("f5", 1);
    assert_eq!(w.ask(&["runs"])["total"], 2);
    assert_eq!(w.sql::<i64>("SELECT count(*) FROM run_sources_v1"), 1);
    assert_eq!(w.sql::<i64>("SELECT count(*) FROM run_functions_v1"), 1);
}

#[test]
fn a_flood_stays_bounded() {
    let w = Workspace::new("flood");
    let out = w.sh_with(&["--run-id", "a", "--max-mb", "1"], "yes 'connected as someone' | head -200000");
    assert_eq!(out.stdout.len(), 200_000 * "connected as someone\n".len());
    let run = w.ask(&["runs", "a"]);
    assert_eq!((&run["run"]["lines"], &run["messages_total"], &run["messages"][0]["count"]), (&json!(200_000), &json!(1), &json!(200_000)));
    assert_eq!(w.sql::<i64>("SELECT count(*) FROM run_events_v1"), 105);
    assert_eq!(run["last_lines"][9]["line_number"], 200_000);
}

#[test]
fn mcp_and_aql_read_the_runs_beside_the_index() {
    let w = Workspace::new("mcp");
    let index = w.0.join(".atto/index/static.sqlite");
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    drop(Store::open(&index).unwrap());
    let call = |tool: &str, args: Value| atto_index::mcp::call_tool(&Store::open_readonly(&index).unwrap(), None, tool, &args);
    assert!(call("atto_index_runs", json!({})).unwrap_err().contains("no runs are recorded"));
    w.sh("a", "echo 'connected as ann'");
    w.sh("b", "echo 'all done here'; exit 1");
    assert_eq!(call("atto_index_runs", json!({})).unwrap()["total"], 2);
    assert_eq!(call("atto_index_runs", json!({"run": "last-good"})).unwrap()["run"]["run_id"], "a");
    assert_eq!(call("atto_index_run_diff", json!({"before": "a", "after": "b"})).unwrap()["verdict"], "broke");
    assert_eq!(call("atto_index_run_function", json!({"target": "finish"})).unwrap()["functions"][0]["answer"], "seen");
    let aql = json!({"query": "call atto_index_run_function\ntarget = \"finish\""});
    assert_eq!(call("execute_aql", aql).unwrap(), call("atto_index_run_function", json!({"target": "finish"})).unwrap());
    assert_eq!(w.ask(&["runs", "a"])["run"]["index_generation"], json!(0));
    // Rebuilding the index leaves the runs alone.
    std::fs::remove_file(&index).unwrap();
    drop(Store::open(&index).unwrap());
    assert_eq!(call("atto_index_runs", json!({})).unwrap()["total"], 2);
    assert!(atto_index::mcp::call_tool(&Store::open_memory().unwrap(), None, "atto_index_runs", &json!({})).unwrap_err().contains("stored in a file"));
}
