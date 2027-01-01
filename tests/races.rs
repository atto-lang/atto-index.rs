//! Race reports stored through the real command and read back through the
//! command, MCP and AQL.
#![cfg(unix)]

use atto_index::store::Store;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const SOURCE: &str = "define actor Account as
  let int balance = 100;
  receive(int amount)
    let seen = self.state.balance;
    self.state.balance = seen + amount;
  end
end
";

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Project {
        let dir = std::env::temp_dir().join(format!("atto-races-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let project = Project(dir);
        project.write(SOURCE);
        project
    }
    fn write(&self, source: &str) {
        std::fs::write(self.0.join("src/bank.atto"), source).unwrap();
    }
    fn index(&self) -> PathBuf {
        self.0.join(".atto/index/static.sqlite")
    }
    fn run(&self, args: &[&str]) -> Result<Value, String> {
        let out = Command::new(env!("CARGO_BIN_EXE_atto-index")).args(args).current_dir(&self.0).output().unwrap();
        match out.status.success() {
            true => Ok(serde_json::from_slice(&out.stdout).unwrap()),
            false => Err(String::from_utf8(out.stderr).unwrap()),
        }
    }
    fn ingest(&self, report: &Value) -> Result<Value, String> {
        std::fs::write(self.0.join("report.json"), report.to_string()).unwrap();
        self.run(&["races", "ingest", "report.json"])
    }
    /// A report about the file as it is now.
    fn report(&self, findings: Value, exhaustive: bool) -> Value {
        let source = std::fs::read(self.0.join("src/bank.atto")).unwrap();
        let status = if findings.as_array().unwrap().is_empty() { "pass" } else { "race" };
        json!({"schema": "atto-race-report/1", "mode": "race", "unix_ms": 1000, "compiler": "atto-llvm", "programs": [{
            "path": "src/bank.atto", "sha256": atto_index::update::hex_sha256(&source), "arguments": [], "stdin": "", "status": status,
            "runs": 40, "orders": 12, "outcomes": 2, "exhaustive": exhaustive, "elapsed_ms": 90, "limits": [], "findings": findings}]})
    }
    fn state(&self) -> Value {
        self.run(&["races"]).unwrap()["races"][0]["state"].clone()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn lost_update() -> Value {
    json!({"class": "lost-update", "subject": "Account.balance", "actor": "Account", "field": "balance",
        "message": "a receive writes over another", "schedule": "3:2", "arguments": [], "stdin": "", "result": "balance = 110",
        "failed": false, "other": {"schedule": "", "result": "balance = 120"}, "replayed": true, "allowed": false,
        "steps": ["Account, message 1 from main: reads balance = 100"],
        "places": [{"line": 4, "access": "read"}, {"line": 5, "access": "write"}]})
}

#[test]
fn a_race_is_found_by_everything_a_reader_would_ask_for() {
    let p = Project::new("ask");
    assert!(p.run(&["races"]).unwrap_err().contains("no race tests are stored"));
    let stored = p.ingest(&p.report(json!([lost_update()]), true)).unwrap();
    assert_eq!((&stored["programs"], &stored["races"]), (&json!(1), &json!(1)));
    for target in ["Account", "Account.balance", "Account.receive", "bank.atto", "src/bank.atto", "src/bank.atto:5", "lost-update"] {
        assert_eq!(p.run(&["races", target]).unwrap()["total"], 1, "{target}");
    }
    for target in ["Other", "Account.owner", "src/bank.atto:6", "ank.atto", "deadlock"] {
        assert_eq!(p.run(&["races", target]).unwrap()["total"], 0, "{target}");
    }
    let race = &p.run(&["races"]).unwrap()["races"][0];
    assert_eq!(race["lines"][1], json!({"at": "src/bank.atto:5", "access": "write"}));
    assert_eq!((&race["state"], &race["schedule"], &race["in_another_order"]), (&json!("open"), &json!("3:2"), &json!("balance = 120")));
}

#[test]
fn only_a_complete_clean_test_marks_a_race_fixed() {
    let p = Project::new("fixed");
    p.ingest(&p.report(json!([lost_update()]), false)).unwrap();
    assert_eq!(p.state(), "open");
    p.write(&SOURCE.replace("seen + amount", "self.state.balance + amount"));
    assert_eq!(p.state(), "source changed, test again");
    // Clean in the orders it tried, but it did not try them all.
    p.ingest(&p.report(json!([]), false)).unwrap();
    assert_eq!(p.state(), "source changed, test again");
    // A complete test with other input, or by a search for inputs, proves nothing here.
    let mut other = p.report(json!([]), true);
    other["programs"][0]["stdin"] = json!("open\n");
    p.ingest(&other).unwrap();
    let mut fuzz = p.report(json!([]), true);
    fuzz["mode"] = json!("fuzz");
    p.ingest(&fuzz).unwrap();
    let mut compiler = p.report(json!([]), true);
    compiler["compiler"] = json!("orescranelift");
    p.ingest(&compiler).unwrap();
    assert_eq!(p.state(), "source changed, test again");
    assert_eq!(p.ingest(&p.report(json!([]), true)).unwrap()["cleared"], 1);
    assert_eq!(p.state(), "fixed");
    // It came back.
    p.write(SOURCE);
    p.ingest(&p.report(json!([lost_update()]), true)).unwrap();
    assert_eq!(p.state(), "open");
}

#[test]
fn a_bad_report_changes_nothing() {
    let p = Project::new("bad");
    p.ingest(&p.report(json!([lost_update()]), true)).unwrap();
    let before = p.run(&["races"]).unwrap();
    let broken = |change: &dyn Fn(&mut Value)| {
        let mut report = p.report(json!([lost_update()]), true);
        let second = report["programs"][0].clone();
        report["programs"].as_array_mut().unwrap().push(second);
        change(&mut report);
        report
    };
    for (name, report) in [
        ("schema", broken(&|r| r["schema"] = json!("atto-race-report/2"))),
        ("mode", broken(&|r| r["mode"] = json!("other"))),
        ("escape", broken(&|r| r["programs"][1]["path"] = json!("../secret.atto"))),
        ("absolute", broken(&|r| r["programs"][1]["path"] = json!("/etc/passwd"))),
        ("digest", broken(&|r| r["programs"][1]["sha256"] = json!("x"))),
        ("negative", broken(&|r| r["programs"][1]["runs"] = json!(-1))),
        ("long", broken(&|r| r["programs"][1]["findings"][0]["message"] = json!("x".repeat(70_000)))),
        ("missing", broken(&|r| { r["programs"][1]["findings"][0].as_object_mut().unwrap().remove("schedule"); })),
    ] {
        assert!(p.ingest(&report).is_err(), "{name}");
    }
    assert_eq!(p.run(&["races"]).unwrap(), before);
}

#[test]
fn old_tests_are_dropped_but_not_the_ones_a_race_refers_to() {
    let p = Project::new("old");
    p.ingest(&p.report(json!([lost_update()]), true)).unwrap();
    for _ in 0..30 {
        p.ingest(&p.report(json!([]), false)).unwrap();
    }
    let db = rusqlite::Connection::open(p.0.join(".atto/index/races.sqlite")).unwrap();
    assert_eq!(db.query_row("SELECT count(*) FROM race_tests_v1", [], |r| r.get::<_, i64>(0)).unwrap(), 21);
    assert_eq!(p.run(&["races"]).unwrap()["total"], 1);
}

#[test]
fn the_file_is_private_and_mcp_aql_and_the_command_agree() {
    use std::os::unix::fs::PermissionsExt;
    let p = Project::new("mcp");
    std::fs::create_dir_all(p.index().parent().unwrap()).unwrap();
    drop(Store::open(&p.index()).unwrap());
    p.ingest(&p.report(json!([lost_update()]), true)).unwrap();
    let mode = std::fs::metadata(p.0.join(".atto/index/races.sqlite")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let call = |tool: &str, args: Value| atto_index::mcp::call_tool(&Store::open_readonly(&p.index()).unwrap(), Some(&p.0), tool, &args).unwrap();
    let asked = call("atto_index_races", json!({"target": "Account"}));
    assert_eq!(asked["total"], 1);
    assert_eq!(asked, call("execute_aql", json!({"query": "call atto_index_races\ntarget = \"Account\""})));
    assert_eq!(asked, p.run(&["races", "Account"]).unwrap());
    // Rebuilding the index leaves the races alone.
    std::fs::remove_file(p.index()).unwrap();
    drop(Store::open(&p.index()).unwrap());
    assert_eq!(call("atto_index_races", json!({}))["total"], 1);
}

#[test]
fn about_an_actor_shows_its_open_races() {
    use atto_index::{facts, ingest::{apply_refresh, PreparedUnit}};
    let p = Project::new("about");
    let unit = facts::parse(&std::fs::read_to_string("tests/fixtures/actors.jsonl").unwrap()).unwrap();
    let source = std::fs::read_to_string("tests/fixtures/src/actors.atto").unwrap();
    std::fs::create_dir_all(p.index().parent().unwrap()).unwrap();
    let mut store = Store::open(&p.index()).unwrap();
    let digest = atto_index::update::hex_sha256(source.as_bytes());
    apply_refresh(&mut store, 0, &[PreparedUnit { size: source.len() as i64, mtime_ns: 1, unit, source }], &[]).unwrap();
    let (path, name, line): (String, String, i64) = store.conn.query_row(
        "SELECT u.path, s.name, s.line FROM code_symbols_v1 s JOIN units u ON u.id=s.unit_id WHERE s.kind='actor' ORDER BY s.line LIMIT 1",
        [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    let call = |tool: &str, args: Value| atto_index::mcp::call_tool(&store, None, tool, &args).unwrap();
    assert!(call("atto_index_about", json!({"target": name})).get("races").is_none());
    let mut race = lost_update();
    race["actor"] = json!(name);
    let mut report = p.report(json!([race]), true);
    report["programs"][0]["path"] = json!(path);
    report["programs"][0]["sha256"] = json!(digest);
    p.ingest(&report).unwrap();
    let about = call("atto_index_about", json!({"target": name}));
    assert_eq!((&about["races"]["total"], &about["races"]["shown"][0]["state"]), (&json!(1), &json!("open")), "{about}");
    // No root is known here, so the source comes from the index itself.
    let race = &call("atto_index_races", json!({"target": name}))["races"][0];
    assert_eq!((&race["source"], &race["actor_declared_at"]), (&json!("same"), &json!(format!("{path}:{line}"))));
    report["programs"][0]["findings"] = json!([]);
    p.ingest(&report).unwrap();
    assert!(call("atto_index_about", json!({"target": name})).get("races").is_none());
}
