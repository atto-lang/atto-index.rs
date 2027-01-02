//! The agent registry and the local web console: real `serve --mcp` and
//! `serve --port` processes over a stand-in compiler.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atto_index::agents::{self, AgentLog, Recorder, Registry, Revoked};
use atto_index::update::hex_sha256;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn temp() -> Temp {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("atto-console-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir.canonicalize().unwrap())
}
fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}
/// Other work on this machine can hold anything up for a while.
fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(Instant::now() < until, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}
fn client(name: &str, version: &str) -> Value {
    json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":name,"version":version}})
}
fn start(db: &Path, name: &str) -> Recorder {
    Recorder::start(AgentLog::History, db, &client(name, "1"), true, false, now()).unwrap()
}
fn sessions(registry: &Path) -> Vec<Value> {
    agents::list(registry, 200).unwrap()["sessions"].as_array().unwrap().clone()
}
fn seen(registry: &Path, name: &str, ready: impl Fn(&Value) -> bool) -> Value {
    wait(name, || sessions(registry).into_iter().find(|s| s["client"] == name && ready(s)))
}

// ------------------------------------------------------------- registry ----

#[test]
fn a_session_is_recorded_from_start_to_end() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = t.0.join("agents.sqlite");
    assert_eq!(agents::path_beside(&db), registry);
    assert_eq!(agents::path_beside(&t.0.join("other.sqlite")), t.0.join("other.agents.sqlite"));
    assert_eq!(agents::list(&registry, 10).unwrap()["sessions"], json!([]));

    let mut log = start(&db, "one");
    log.request();
    log.call("atto_index_callers", now(), Duration::from_millis(7), true, 100);
    log.call("atto_index_paths", now(), Duration::from_millis(30), false, 20);
    let s = seen(&registry, "one", |s| s["calls"] == 2);
    assert_eq!((&s["state"], &s["errors"], &s["slowest_ms"]), (&json!("connected"), &json!(1), &json!(30)));
    assert_eq!((&s["reply_bytes"], &s["pid"]), (&json!(120), &json!(std::process::id())));
    assert_eq!((&s["auto_refresh"], &s["pr_analysis"]), (&json!(true), &json!(false)));
    assert_eq!(s["recent_calls"][0]["tool"], "atto_index_paths");
    assert_eq!(s["recent_calls"][0]["ok"], false);
    assert_eq!(std::fs::metadata(&registry).unwrap().permissions().mode() & 0o777, 0o600);

    log.end("closed");
    let s = seen(&registry, "one", |s| s["state"] == "gone");
    assert_eq!(s["gone_reason"], "closed");
    assert!(!db.exists(), "the index itself is never touched");
    // Leaving without a reason is an error path of the server.
    drop(start(&db, "two"));
    assert_eq!(seen(&registry, "two", |s| s["state"] == "gone")["gone_reason"], "failed");
}

#[test]
fn hostile_client_names_are_bounded_single_lines() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    for (name, shown) in [
        ("<script>alert(1)</script>", "<script>alert(1)</script>".to_string()),
        ("a\nb\u{202e}c\u{200b}d\0", "a\u{fffd}b\u{fffd}c\u{fffd}d\u{fffd}".into()),
        ("'; DROP TABLE agent_sessions_v1; --", "'; DROP TABLE agent_sessions_v1; --".into()),
        (&"é".repeat(50_000), format!("{}…", "é".repeat(79))),
    ] {
        let log = Recorder::start(AgentLog::History, &db, &client(name, &"9".repeat(900)), false, false, now()).unwrap();
        let s = seen(&registry, &shown, |_| true);
        assert_eq!(s["version"].as_str().unwrap().chars().count(), 40);
        log.end("closed");
    }
    // Missing or wrongly typed fields are not a reason to fail.
    let _log = Recorder::start(AgentLog::History, &db, &json!({"clientInfo": 5}), false, false, now()).unwrap();
    seen(&registry, "", |_| true);
}

fn insert(conn: &Connection, n: usize, pid: u32, seen: i64, asked: i64) -> String {
    insert_as(conn, n, pid, seen, asked, true)
}
fn insert_as(conn: &Connection, n: usize, pid: u32, seen: i64, asked: i64, keep: bool) -> String {
    let id = format!("{n:032x}");
    conn.execute(
        "INSERT INTO agent_sessions_v1(session_id,pid,client_name,client_version,protocol,auto_refresh,allow_pr,keep,started_ms,last_seen_ms,last_request_ms) VALUES(?1,?2,?3,'1','p',0,0,?6,?4,?4,?5)",
        params![id, pid, format!("s{n}"), seen, asked, keep],
    )
    .unwrap();
    id
}

#[test]
fn old_sessions_and_calls_are_pruned_and_live_ones_kept() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    start(&db, "first").end("closed");
    let conn = Connection::open(&registry).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    insert(&conn, 1, 1, now() - agents::KEEP_MS - 1, 0);
    insert(&conn, 2, std::process::id(), now(), now());
    for n in 3..260 {
        insert(&conn, n, 1, now() - agents::STALE_MS - 1000, 0);
    }
    let mut log = start(&db, "last");
    for _ in 0..230 {
        log.call("atto_index_status", now(), Duration::from_millis(1), true, 1);
    }
    seen(&registry, "last", |s| s["calls"] == 230);
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    // The live session is older than the newest 200 and stays anyway.
    assert_eq!(count("SELECT count(*) FROM agent_sessions_v1"), agents::MAX_SESSIONS + 1);
    assert_eq!(count("SELECT count(*) FROM agent_sessions_v1 WHERE client_name IN ('s1','first')"), 0);
    assert_eq!(count("SELECT count(*) FROM agent_sessions_v1 WHERE client_name='s2'"), 1);
    assert_eq!(count("SELECT count(*) FROM agent_calls_v1"), agents::MAX_CALLS);
    assert_eq!(count("SELECT min(ordinal) FROM agent_calls_v1"), 31);
}

fn rows(registry: &Path) -> (i64, i64) {
    let conn = Connection::open(registry).unwrap();
    let count = |table: &str| conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
    (count("agent_sessions_v1"), count("agent_calls_v1"))
}

#[test]
fn without_a_history_nothing_about_a_session_stays_behind() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    assert!(Recorder::start(AgentLog::Off, &db, &client("off", "1"), false, false, now()).is_none());
    assert!(!registry.exists());

    let name = "NAME-THAT-MUST-NOT-STAY";
    let mut log = Recorder::start(AgentLog::default(), &db, &client(name, "1"), true, false, now()).unwrap();
    // Fewer than the queue holds, so none is dropped.
    for _ in 0..150 {
        log.call("atto_index_callers", now(), Duration::from_millis(7), true, 100);
    }
    let s = seen(&registry, name, |s| s["calls"] == 150);
    assert_eq!((&s["state"], &s["slowest_ms"]), (&json!("connected"), &json!(7)), "shown in full while connected");
    log.end("closed");
    wait("the session to be deleted", || (rows(&registry) == (0, 0)).then_some(()));
    for file in std::fs::read_dir(&t.0).unwrap() {
        let path = file.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        for text in [name, "atto_index_callers"] {
            assert!(!bytes.windows(text.len()).any(|b| b == text.as_bytes()), "{text} in {}", path.display());
        }
    }
}

#[test]
fn a_crash_without_a_history_is_hidden_and_then_deleted() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    start(&db, "kept").end("closed");
    let conn = Connection::open(&registry).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    let mut dead = Command::new("true").spawn().unwrap();
    dead.wait().unwrap();
    insert_as(&conn, 1, dead.id(), now(), now(), false);
    insert_as(&conn, 2, std::process::id(), now(), now(), false);
    insert_as(&conn, 3, dead.id(), now() - agents::STALE_MS - 1000, 0, false);
    let all = agents::list(&registry, 200).unwrap();
    let names: Vec<&str> = all["sessions"].as_array().unwrap().iter().map(|s| s["client"].as_str().unwrap()).collect();
    assert_eq!(names, ["s2", "kept"]);
    assert_eq!((&all["live"], &all["total"]), (&json!(1), &json!(2)));

    // The next server to record anything deletes only what stopped reporting.
    let _next = start(&db, "next");
    seen(&registry, "next", |_| true);
    let left: i64 = conn.query_row("SELECT count(*) FROM agent_sessions_v1 WHERE client_name='s3'", [], |r| r.get(0)).unwrap();
    assert_eq!((left, rows(&registry).0), (0, 4));
}

#[test]
fn liveness_needs_a_process_and_a_heartbeat() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    start(&db, "first").end("closed");
    let conn = Connection::open(&registry).unwrap();
    let mut dead = Command::new("true").spawn().unwrap();
    dead.wait().unwrap();
    let me = std::process::id();
    let stale = now() - agents::STALE_MS - 5000;
    let ids = [
        insert(&conn, 1, me, now(), now()),
        insert(&conn, 2, me, now(), now() - agents::IDLE_MS - 1000),
        insert(&conn, 3, dead.id(), now(), now()),
        insert(&conn, 4, me, stale, stale),
    ];
    let all = sessions(&registry);
    let state = |id: &String| {
        let s = all.iter().find(|s| s["id"] == id.as_str()).unwrap();
        (s["state"].as_str().unwrap().to_owned(), s["gone_reason"].as_str().unwrap_or("").to_owned())
    };
    assert_eq!(state(&ids[0]), ("connected".into(), "".into()));
    assert_eq!(state(&ids[1]), ("idle".into(), "".into()));
    assert_eq!(state(&ids[2]), ("gone".into(), "process_ended".into()));
    assert_eq!(state(&ids[3]), ("gone".into(), "no_heartbeat".into()));
    assert_eq!(Registry::revoke(&registry, &ids[2]).unwrap(), Revoked::Gone);
    assert_eq!(Registry::revoke(&registry, &ids[3]).unwrap(), Revoked::Gone);
    assert_eq!(Registry::revoke(&registry, &"f".repeat(32)).unwrap(), Revoked::Unknown);
    assert_eq!(Registry::revoke(&t.0.join("none.sqlite"), &ids[0]).unwrap(), Revoked::Unknown);
    assert!(!t.0.join("none.sqlite").exists());
}

#[test]
fn only_the_revoked_session_is_told_to_stop() {
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    let (one, two) = (start(&db, "one"), start(&db, "two"));
    let id = seen(&registry, "one", |_| true)["id"].as_str().unwrap().to_owned();
    seen(&registry, "two", |_| true);
    assert!(!one.revoked() && !two.revoked());
    assert_eq!(Registry::revoke(&registry, &id).unwrap(), Revoked::Asked);
    assert!(one.revoked() && !two.revoked());
    assert_eq!(seen(&registry, "one", |_| true)["disconnect_requested"], true);
    one.end("disconnected");
    assert_eq!(Registry::revoke(&registry, &id).unwrap(), Revoked::Gone);
}

#[test]
fn a_broken_or_locked_registry_never_holds_up_the_session() {
    let quick = |db: &Path| {
        let begun = Instant::now();
        let mut log = start(db, "any");
        for _ in 0..1000 {
            log.request();
            assert!(!log.revoked());
            log.call("atto_index_status", now(), Duration::ZERO, true, 1);
        }
        let took = begun.elapsed();
        assert!(took < Duration::from_secs(5), "1000 requests took {took:?}");
    };
    let t = temp();
    let db = t.0.join("static.sqlite");
    let registry = agents::path_beside(&db);
    std::fs::write(&registry, "not a database ".repeat(100)).unwrap();
    quick(&db);
    assert!(agents::list(&registry, 10).is_err());
    assert!(std::fs::read(&registry).unwrap().starts_with(b"not a database"), "left for a person to look at");

    std::fs::remove_file(&registry).unwrap();
    let lock = Connection::open(&registry).unwrap();
    lock.execute_batch("BEGIN EXCLUSIVE; CREATE TABLE x(a);").unwrap();
    quick(&db);

    // No folder means no index, and recording does not make one.
    let missing = t.0.join("none/static.sqlite");
    quick(&missing);
    assert!(!t.0.join("none").exists());
}

// -------------------------------------------------------- real processes ----

const COMPILER: &str = r#"#!/bin/sh
here=$(dirname "$0")
while [ $# -gt 0 ]; do
  case "$1" in
    --index) out=$2; shift ;;
    --index-unit) unit=$2; shift ;;
  esac
  shift
done
[ "$unit" = probe.atto ] || while [ -e "$here/hold" ]; do sleep 0.05; done
[ "$unit" != probe.atto ] && [ -e "$here/fail" ] && { exit 3; }
cp "$here/$unit.jsonl" "$out"
"#;

/// A workspace of one file with a compiler that always accepts it.
struct Workspace {
    dir: Temp,
}
impl Workspace {
    fn new() -> Workspace {
        let dir = temp();
        let w = Workspace { dir };
        std::fs::create_dir(w.root()).unwrap();
        std::fs::write(w.attoc(), COMPILER).unwrap();
        std::fs::set_permissions(w.attoc(), std::fs::Permissions::from_mode(0o700)).unwrap();
        w.facts("probe.atto", "pub fnc main(): int {\n  return 0;\n}\n");
        w.write("fnc main(): int { return 1; }\n");
        w
    }
    fn root(&self) -> PathBuf {
        self.dir.0.join("my work")
    }
    fn attoc(&self) -> PathBuf {
        self.dir.0.join("attoc")
    }
    fn registry(&self) -> PathBuf {
        self.root().join(".atto/index/agents.sqlite")
    }
    fn facts(&self, unit: &str, source: &str) {
        let facts = [
            json!({"kind":"unit","schema":atto_index::facts::SCHEMA,"unit":unit,"source_sha256":hex_sha256(source.as_bytes()),
                "compiler":"stand-in","compiler_version":"1","compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"lines":1,"dependencies":[]}),
            json!({"kind":"function","id":"main/0","qname":"main","arity":0,"owner":"top","ret":"int","suspends":false,
                "line":1,"col":1,"end_line":1,"coverage":"full","gaps":[],"rejected":null}),
        ];
        std::fs::write(self.dir.0.join(format!("{unit}.jsonl")), facts.map(|v| v.to_string() + "\n").concat()).unwrap();
    }
    fn write(&self, source: &str) {
        std::fs::write(self.root().join("main.atto"), source).unwrap();
        self.facts("main.atto", source);
    }
    fn index(&self) {
        let out = bin().arg("update").arg(self.root()).arg("--attoc").arg(self.attoc()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    fn console(&self, flags: &[&str]) -> Web {
        let (root, attoc) = (self.root(), self.attoc());
        Web::start(&[&["--root", root.to_str().unwrap(), "--attoc", attoc.to_str().unwrap()], flags].concat(), &[])
    }
}

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_atto-index"));
    c.env_remove("ATTO_WEB_TOKEN").env_remove("ATTO_INDEX_SESSIONS_DB");
    c
}

struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Mcp {
    fn start(command: &mut Command, name: &str) -> Mcp {
        let mut c = Mcp::greet(command, name);
        c.send(json!({"method":"notifications/initialized"}));
        c
    }
    /// The first half of the handshake.
    fn greet(command: &mut Command, name: &str) -> Mcp {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut c = Mcp { child, input, output };
        let init = c.ask(json!({"id":0,"method":"initialize","params":client(name, "1.2")}));
        assert_eq!(init["result"]["serverInfo"]["name"], "atto-index");
        c
    }
    fn send(&mut self, mut message: Value) {
        message["jsonrpc"] = json!("2.0");
        writeln!(self.input, "{message}").unwrap();
    }
    fn ask(&mut self, message: Value) -> Value {
        self.send(message);
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        self.ask(json!({"id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}))
    }
    /// Close the input and return the exit status and stderr.
    fn finish(mut self) -> (bool, String) {
        drop(self.input);
        let mut text = String::new();
        self.child.stderr.take().unwrap().read_to_string(&mut text).unwrap();
        (self.child.wait().unwrap().success(), text)
    }
}

struct Web {
    child: Child,
    port: u16,
    token: String,
}
impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Web {
    fn start(flags: &[&str], env: &[(&str, &Path)]) -> Web {
        let mut child = bin().args(["serve", "--port", "0"]).args(flags).envs(env.iter().copied()).stderr(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap()).read_line(&mut line).unwrap();
        let (address, token) = line.trim().split_once("/#token=").unwrap_or_else(|| panic!("{line}"));
        let port = address.rsplit(':').next().unwrap().parse().unwrap();
        assert!(address.ends_with(&format!("http://127.0.0.1:{port}")), "{line}");
        Web { child, port, token: token.into() }
    }
    fn raw(&self, request: &str) -> (u16, String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let _ = s.shutdown(Shutdown::Write);
        let mut out = String::new();
        if s.read_to_string(&mut out).is_err() && out.is_empty() {
            // The server stopped reading and closed the connection.
            return (0, String::new(), String::new());
        }
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        (head.split(' ').nth(1).unwrap().parse().unwrap(), head.into(), body.into())
    }
    fn request(&self, method: &str, path: &str, host: &str, origin: &str, token: &str, body: &str) -> (u16, String) {
        let (status, _, body) = self.raw(&format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        (status, body)
    }
    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let host = format!("127.0.0.1:{}", self.port);
        let (status, text) = self.request("POST", path, &host, &format!("http://{host}"), &self.token, &body.to_string());
        (status, serde_json::from_str(&text).unwrap_or_else(|_| panic!("{status} {text}")))
    }
    fn get(&self, path: &str) -> Value {
        let (status, v) = self.post(path, Value::Null);
        assert_eq!(status, 200, "{path}: {v}");
        v
    }
    fn overview(&self, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        wait(what, || Some(self.get("/api/overview")).filter(&ready))
    }
}

const ENDPOINTS: [(&str, &str); 7] = [
    ("/api/schema", "null"),
    ("/api/query", "\"FROM index.manifest\""),
    ("/api/overview", "null"),
    ("/api/agents", "null"),
    ("/api/server", "null"),
    ("/api/refresh", "\"changed\""),
    ("/api/disconnect", "\"00000000000000000000000000000000\""),
];

#[test]
fn every_endpoint_needs_the_token_the_right_host_and_a_post() {
    let w = Workspace::new();
    w.index();
    let web = w.console(&["--allow-control"]);
    let host = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{host}");
    let evil = format!("evil.test:{}", web.port);
    assert_eq!(atto_index::console::ENDPOINTS.to_vec(), ENDPOINTS.map(|e| e.0).to_vec());
    for (path, body) in ENDPOINTS {
        let ask = |method: &str, host: &str, origin: &str, token: &str, body: &str| web.request(method, path, host, origin, token, body).0;
        assert_eq!(ask("POST", &host, &origin, &"x".repeat(64), body), 403, "{path}: wrong token");
        assert_eq!(ask("POST", &host, &origin, "", body), 403, "{path}: no token");
        assert_eq!(ask("POST", &evil, &format!("http://{evil}"), &web.token, body), 403, "{path}: wrong host");
        assert_eq!(ask("POST", &host, "http://evil.test", &web.token, body), 403, "{path}: wrong origin");
        assert_eq!(ask("POST", &host, "null", &web.token, body), 403, "{path}: opaque origin");
        assert_eq!(ask("GET", &host, &origin, &web.token, ""), 404, "{path}: GET");
        assert_eq!(ask("DELETE", &host, &origin, &web.token, ""), 400, "{path}: DELETE");
        assert_eq!(ask("POST", &host, &origin, &web.token, "{\"path\":\"/etc\"}"), 400, "{path}: an object");
        assert_eq!(ask("POST", &host, &origin, &web.token, "nonsense"), 400, "{path}: not JSON");
        let long = ask("POST", &host, &origin, &web.token, &format!("\"{}\"", "x".repeat(20_000)));
        assert!(matches!(long, 0 | 400), "{path}: too long: {long}");
    }
    assert!(web.get("/api/overview")["job"].is_null(), "no refused request started a refresh");
    for bad in [json!("../x"), json!("CHANGED"), json!(""), json!(null), json!(true)] {
        assert_eq!(web.post("/api/refresh", bad.clone()).0, 400, "{bad}");
        assert_eq!(web.post("/api/disconnect", bad.clone()).0, 400, "{bad}");
    }
    assert_eq!(web.post("/api/disconnect", json!("0".repeat(32))).0, 404);
    assert_eq!(web.raw("GET /api/none HTTP/1.1\r\n\r\n").0, 400);
}

#[test]
fn pages_are_served_under_a_strict_policy_and_silence_does_not_block_them() {
    let w = Workspace::new();
    let web = w.console(&[]);
    // A browser opens spare connections and says nothing on them.
    let _silent: Vec<TcpStream> = (0..8).map(|_| TcpStream::connect(("127.0.0.1", web.port)).unwrap()).collect();
    let begun = Instant::now();
    for path in ["/", "/app.js", "/style.css", "/icon.svg"] {
        let (status, head, body) = web.raw(&format!("GET {path} HTTP/1.1\r\nHost: localhost:{}\r\n\r\n", web.port));
        assert_eq!(status, 200);
        assert!(head.contains("default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'"), "{head}");
        assert!(!head.contains("unsafe") && head.contains("Cache-Control: no-store"));
        assert!(!body.contains(&web.token) && !body.contains("http://") || path == "/icon.svg");
        assert_eq!(web.raw(&format!("GET {path} HTTP/1.1\r\nHost: evil.test\r\n\r\n")).0, 403);
    }
    assert!(begun.elapsed() < Duration::from_secs(3), "{:?}", begun.elapsed());
    let page = web.raw(&format!("GET / HTTP/1.1\r\nHost: localhost:{}\r\n\r\n", web.port)).2;
    assert!(!page.contains("style=") && !page.contains("onclick") && page.matches("<script").count() == 1);
}

#[test]
fn the_token_is_new_each_time_or_the_operators_own() {
    let w = Workspace::new();
    let (a, b) = (w.console(&[]), w.console(&[]));
    assert_ne!(a.token, b.token);
    assert!(a.token.len() == 64 && a.token.bytes().all(|c| c.is_ascii_hexdigit()));
    let own = "my-own-token_".repeat(4);
    let root = w.root();
    let c = Web::start(&["--root", root.to_str().unwrap()], &[("ATTO_WEB_TOKEN", Path::new(&own))]);
    assert_eq!(c.token, own);
    c.get("/api/schema");
    for (token, flags) in [("short", vec![]), ("", vec![]), (own.as_str(), vec!["--allow-control", "--allow-control"]), (own.as_str(), vec!["--control"])] {
        let out = bin().args(["serve", "--port", "0", "--root"]).arg(&root).args(&flags).env("ATTO_WEB_TOKEN", token).output().unwrap();
        assert!(!out.status.success(), "{token} {flags:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("#token="));
    }
}

#[test]
fn controls_are_off_until_the_operator_allows_them() {
    let w = Workspace::new();
    w.index();
    let mut agent = Mcp::start(bin().args(["serve", "--mcp", "--root"]).arg(w.root()), "agent");
    let id = seen(&w.registry(), "agent", |_| true)["id"].clone();
    let web = w.console(&[]);
    for (path, body) in [("/api/refresh", json!("all")), ("/api/disconnect", id.clone())] {
        let (status, v) = web.post(path, body);
        assert_eq!(status, 403);
        assert!(v["error"].as_str().unwrap().contains("--allow-control"), "{v}");
    }
    let v = web.get("/api/overview");
    assert_eq!(v["control"]["allowed"], false);
    assert!(v["control"]["reason"].as_str().unwrap().contains("--allow-control") && v["job"].is_null());
    assert!(agent.tool("atto_index_status", json!({}))["result"].is_object());

    // Allowed, but the operator named only a database: there is nothing to scan.
    let db = w.root().join(".atto/index/static.sqlite");
    let web = Web::start(&["--db", db.to_str().unwrap(), "--allow-control"], &[]);
    let (status, v) = web.post("/api/refresh", json!("all"));
    assert_eq!(status, 409);
    assert!(v["error"].as_str().unwrap().contains("--root"), "{v}");
    let v = web.get("/api/overview");
    assert_eq!((&v["workspace"], &v["freshness"]["state"]), (&Value::Null, &json!("unknown")));
    assert!(agent.finish().0);
}

#[test]
fn refresh_makes_updates_and_keeps_the_index_one_run_at_a_time() {
    let w = Workspace::new();
    let web = w.console(&["--allow-control"]);
    assert_eq!(web.get("/api/overview")["index"], json!({"exists": false}));
    let finished = |n: i64| move |v: &Value| v["job"]["number"] == n && v["job"]["state"] != "running";

    std::fs::write(w.dir.0.join("hold"), "").unwrap();
    assert_eq!(web.post("/api/refresh", json!("changed")), (202, json!({"job": 1})));
    let v = web.overview("the compiler to start", |v| v["job"]["to_compile"] == 1);
    assert_eq!((&v["job"]["state"], &v["job"]["compiled"]), (&json!("running"), &json!(0)));
    assert_eq!(web.post("/api/refresh", json!("all")).0, 409);
    std::fs::remove_file(w.dir.0.join("hold")).unwrap();
    let v = web.overview("the first refresh", finished(1));
    assert_eq!((&v["job"]["state"], &v["job"]["result"]["reindexed"]), (&json!("done"), &json!(1)), "{v}");
    assert_eq!((&v["index"]["units"], &v["index"]["functions"], &v["index"]["rejected_units"]), (&json!(1), &json!(1), &json!(0)));
    assert_eq!(v["index"]["compilers"], json!([{"name":"stand-in","version":"1","files":1}]));
    assert!(v["index"]["size_bytes"].as_u64().unwrap() > 0 && v["index"]["written_ms"].as_i64().unwrap() > 0);
    web.overview("a fresh index", |v| v["freshness"]["state"] == "fresh");

    web.post("/api/refresh", json!("changed"));
    assert_eq!(web.overview("a refresh without changes", finished(2))["job"]["result"]["unchanged"], 1);
    web.post("/api/refresh", json!("all"));
    assert_eq!(web.overview("a full refresh", finished(3))["job"]["result"]["reindexed"], 1);

    w.write("fnc main(): int { return 2; }\n");
    std::fs::write(w.root().join("new.atto"), "").unwrap();
    let v = web.overview("the edit to be noticed", |v| v["freshness"]["new"]["count"] == 1);
    assert_eq!(v["freshness"]["state"], "changed");
    assert_eq!(v["freshness"]["changed"], json!({"count": 1, "files": ["main.atto"]}));
    std::fs::remove_file(w.root().join("new.atto")).unwrap();

    std::fs::write(w.dir.0.join("fail"), "").unwrap();
    let generation = v["index"]["generation"].clone();
    web.post("/api/refresh", json!("changed"));
    let v = web.overview("a failed refresh", finished(4));
    assert_eq!((&v["job"]["state"], &v["index"]["generation"]), (&json!("failed"), &generation));
    assert!(v["job"]["error"].as_str().unwrap().contains("main.atto"), "{v}");
    assert_eq!(web.post("/api/query", json!("FROM index.symbol WHERE target eq \"main\"")).0, 200);
}

#[test]
fn a_real_mcp_process_shows_up_and_can_be_disconnected() {
    let w = Workspace::new();
    w.index();
    let web = w.console(&["--allow-control"]);
    assert_eq!(web.get("/api/agents")["sessions"], json!([]));
    let serve = || {
        let mut c = bin();
        c.args(["serve", "--mcp", "--agent-history", "--root"]).arg(w.root());
        c
    };
    let mut agent = Mcp::start(&mut serve(), "<b>agent</b>");
    let mut other = Mcp::start(&mut serve(), "other");
    let secret = "ARGUMENT-THAT-MUST-NOT-BE-STORED";
    assert_eq!(agent.tool("atto_index_resolve", json!({"target":"main"}))["result"]["isError"], false);
    assert_eq!(agent.tool("atto_index_describe", json!({"target":secret}))["result"]["isError"], true);
    assert_eq!(agent.tool(&format!("tool-{secret}"), json!({}))["result"]["isError"], true);
    let find = |name: &str, ready: &dyn Fn(&Value) -> bool| {
        wait(name, || web.get("/api/agents")["sessions"].as_array().unwrap().iter().find(|s| s["client"] == name && ready(s)).cloned())
    };
    let s = find("<b>agent</b>", &|s| s["calls"] == 3);
    assert_eq!((&s["state"], &s["errors"], &s["version"]), (&json!("connected"), &json!(2), &json!("1.2")));
    assert_eq!(s["pid"], json!(agent.child.id()));
    let tools: Vec<&str> = s["recent_calls"].as_array().unwrap().iter().map(|c| c["tool"].as_str().unwrap()).collect();
    assert_eq!(tools, ["unknown tool", "atto_index_describe", "atto_index_resolve"]);
    assert!(s["recent_calls"][2]["reply_bytes"].as_i64().unwrap() > 50);
    for file in std::fs::read_dir(w.root().join(".atto/index")).unwrap() {
        let path = file.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.windows(secret.len()).any(|b| b == secret.as_bytes()), "{}", path.display());
    }

    assert_eq!(web.post("/api/disconnect", s["id"].clone()).0, 202);
    assert_eq!(find("<b>agent</b>", &|_| true)["disconnect_requested"], true);
    let last = agent.ask(json!({"id":"after","method":"tools/list"}));
    assert_eq!((&last["id"], &last["error"]["code"]), (&json!("after"), &json!(-32010)));
    assert!(last["error"]["message"].as_str().unwrap().contains("disconnected"));
    let (ok, stderr) = agent.finish();
    assert!(ok && stderr.is_empty(), "{stderr}");
    assert_eq!(find("<b>agent</b>", &|s| s["state"] == "gone")["gone_reason"], "disconnected");
    assert_eq!(web.post("/api/disconnect", s["id"].clone()).0, 409);

    // The other one never noticed. Killing it is not a clean end.
    assert!(other.ask(json!({"id":2,"method":"ping"}))["result"].is_object());
    other.child.kill().unwrap();
    other.child.wait().unwrap();
    assert_eq!(find("other", &|s| s["state"] == "gone")["gone_reason"], "process_ended");
}

#[test]
fn a_client_is_listed_from_the_end_of_the_handshake_until_it_leaves() {
    let w = Workspace::new();
    w.index();
    let web = w.console(&["--allow-control"]);
    let serve = || {
        let mut c = bin();
        c.args(["serve", "--mcp", "--root"]).arg(w.root());
        c
    };
    let names = || -> Vec<String> {
        let mut all: Vec<String> = web.get("/api/agents")["sessions"].as_array().unwrap().iter().map(|s| s["client"].as_str().unwrap().into()).collect();
        all.sort();
        all
    };
    let mut slow = Mcp::greet(&mut serve(), "slow");
    let leaves = Mcp::start(&mut serve(), "leaves");
    let mut crashes = Mcp::start(&mut serve(), "crashes");
    let mut asked = Mcp::start(&mut serve(), "asked");
    wait("the ready clients", || (names() == ["asked", "crashes", "leaves"]).then_some(()));
    slow.send(json!({"method":"notifications/initialized"}));
    wait("the slow client", || (names().len() == 4).then_some(()));

    assert!(leaves.finish().0);
    crashes.child.kill().unwrap();
    crashes.child.wait().unwrap();
    let id = web.get("/api/agents")["sessions"].as_array().unwrap().iter().find(|s| s["client"] == "asked").unwrap()["id"].clone();
    assert_eq!(web.post("/api/disconnect", id).0, 202);
    assert_eq!(asked.ask(json!({"id":1,"method":"ping"}))["error"]["code"], -32010);
    assert!(asked.finish().0);
    wait("only the slow client to be left", || (names() == ["slow"]).then_some(()));
    assert!(slow.finish().0);
    wait("an empty list", || names().is_empty().then_some(()));

    let both = serve().args(["--agent-history", "--no-agent-log"]).stdin(Stdio::null()).output().unwrap();
    assert!(!both.status.success() && String::from_utf8_lossy(&both.stderr).contains("exclude each other"));
}

#[test]
fn recording_can_be_turned_off_and_a_broken_registry_is_mentioned_once() {
    let w = Workspace::new();
    w.index();
    let serve = |extra: &[&str]| {
        let mut c = bin();
        c.args(["serve", "--mcp", "--root"]).arg(w.root()).args(extra);
        c
    };
    let use_it = |mut c: Mcp| {
        for _ in 0..3 {
            assert_eq!(c.tool("atto_index_resolve", json!({"target":"main"}))["result"]["isError"], false);
        }
        c.finish()
    };
    let (ok, stderr) = use_it(Mcp::start(&mut serve(&["--no-agent-log"]), "quiet"));
    assert!(ok && stderr.is_empty() && !w.registry().exists(), "{stderr}");

    std::fs::write(w.registry(), "garbage".repeat(1000)).unwrap();
    let (ok, stderr) = use_it(Mcp::start(&mut serve(&[]), "unlucky"));
    assert!(ok);
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(stderr.contains("Queries are not affected"));
    let web = w.console(&["--allow-control"]);
    assert_eq!(web.post("/api/agents", Value::Null).0, 503);
    assert_eq!(web.post("/api/disconnect", json!("0".repeat(32))).0, 503);
    assert_eq!(web.get("/api/overview")["index"]["units"], 1, "the rest of the console works");
}

#[test]
fn the_operator_can_choose_the_registry_file() {
    let w = Workspace::new();
    w.index();
    let chosen = w.dir.0.join("sessions.sqlite");
    let env = ("ATTO_INDEX_SESSIONS_DB", chosen.as_path());
    let agent = Mcp::start(bin().args(["serve", "--mcp", "--root"]).arg(w.root()).env(env.0, env.1), "chosen");
    let root = w.root();
    let web = Web::start(&["--root", root.to_str().unwrap()], &[env]);
    let data = wait("the session", || {
        let (status, v) = web.post("/api/query", json!(":sessions"));
        assert_eq!(status, 200);
        (v["data"]["sessions"].as_array().unwrap().len() == 1).then(|| v["data"].clone())
    });
    assert_eq!((&data["server"], &data["transport"]), (&json!("atto-index"), &json!("stdio")));
    let s = &data["sessions"][0];
    assert_eq!((&s["client"], &s["version"], &s["pr_analysis"]), (&json!("chosen"), &json!("1.2"), &json!(false)));
    assert!(s["age_seconds"].as_i64().unwrap() < 30 && s["pid"].is_i64());
    assert!(!w.registry().exists());
    assert!(agent.finish().0);
    // Only live sessions are in this list.
    wait("the end", || (web.post("/api/query", json!(":sessions")).1["data"]["sessions"] == json!([])).then_some(()));

    // Not a relative path, and never the index itself.
    for bad in [PathBuf::from("sessions.sqlite"), w.root().join(".atto/index/static.sqlite")] {
        let out = bin().args(["serve", "--port", "0", "--root"]).arg(w.root()).env(env.0, &bad).output().unwrap();
        assert!(!out.status.success());
        let agent = Mcp::start(bin().args(["serve", "--mcp", "--root"]).arg(w.root()).env(env.0, &bad), "bad");
        let (ok, stderr) = agent.finish();
        assert!(ok && stderr.contains("ATTO_INDEX_SESSIONS_DB"), "{stderr}");
    }
}

#[test]
fn the_shown_setup_starts_a_working_server() {
    let w = Workspace::new();
    w.index();
    let web = w.console(&[]);
    let v = web.get("/api/server");
    let tools = v["tools"].as_array().unwrap();
    assert!(tools.iter().all(|t| !t["description"].as_str().unwrap().is_empty()));
    let gated: Vec<&str> = tools.iter().filter(|t| t["needs_allow_pr"] == true).map(|t| t["name"].as_str().unwrap()).collect();
    assert!(gated.contains(&"atto_index_pr") && !gated.contains(&"atto_index_callers"), "{gated:?}");
    // The folder name has a space, so the shell command has to quote it.
    assert!(v["setup"]["claude"].as_str().unwrap().ends_with(&format!("--root '{}'", w.root().display())), "{v}");
    for setup in ["setup", "setup_refreshing"] {
        let config: Value = serde_json::from_str(v[setup]["json"].as_str().unwrap()).unwrap();
        let server = &config["mcpServers"]["atto-index"];
        let args: Vec<&str> = server["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
        assert_eq!(args.contains(&"--auto-refresh"), setup == "setup_refreshing");
        let mut c = Mcp::start(Command::new(server["command"].as_str().unwrap()).args(args).current_dir("/"), setup);
        assert_eq!(c.tool("atto_index_resolve", json!({"target":"main"}))["result"]["isError"], false);
        // What the server lists is what the page lists without --allow-pr.
        let listed = c.ask(json!({"id":5,"method":"tools/list"}))["result"]["tools"].as_array().unwrap().len();
        assert_eq!(listed, tools.len() - gated.len());
        assert!(c.finish().0);
    }
}

#[test]
fn incident_discovery_follows_the_runtime_attachment() {
    let w = Workspace::new();
    w.index();
    let runtime = w.root().join("example.sqlite");
    rusqlite::Connection::open(&runtime).unwrap().execute_batch("CREATE TABLE fixture(n)").unwrap();
    let listed = |flags: &[&str]| {
        let web = w.console(flags);
        web.get("/api/server")["tools"].as_array().unwrap().iter().any(|t| t["name"] == "atto_index_incident")
    };
    assert!(!listed(&[]));
    assert!(listed(&["--attach", &format!("runtime={}", runtime.display())]));
}
