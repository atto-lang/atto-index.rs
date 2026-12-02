//! A5: a real MCP client exchange over stdio against the built binary.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

struct Client {
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
}

impl Client {
    fn send(&mut self, m: Value) {
        writeln!(self.stdin, "{m}").unwrap();
    }
    fn rpc(&mut self, m: Value) -> Value {
        self.send(m);
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

#[test]
fn a5_mcp_stdio_roundtrip() {
    let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let db = std::env::temp_dir().join(format!("atto-index-mcp-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let st = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .args([
            "ingest",
            fx.join("pay.jsonl").to_str().unwrap(),
            "--source",
            fx.join("src/pay.atto").to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let mut child = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .args(["serve", "--mcp", "--db", db.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut c = Client {
        stdin: child.stdin.take().unwrap(),
        out: BufReader::new(child.stdout.take().unwrap()),
    };
    let init = c.rpc(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "atto-index");
    c.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"})); // no reply expected
    let tools = c.rpc(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(tools["id"], 2, "a notification must not produce a response");
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"atto_index_paths") && names.contains(&"atto_index_related"));
    assert!(names.contains(&"atto_query"));
    assert!(names.contains(&"atto_index_agent_profile"));
    let profile = c.rpc(json!({"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"atto_index_agent_profile","arguments":{}}}));
    assert_eq!(profile["result"]["isError"], false);
    let output = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .arg("agent-profile")
        .output()
        .unwrap();
    assert!(output.status.success());
    let cli: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(profile["result"]["structuredContent"], cli);
    assert_eq!(cli["compliance"], "NOT_VERIFIED");
    let rejected = c.rpc(json!({"jsonrpc":"2.0","id":31,"method":"tools/call","params":{"name":"atto_index_agent_profile","arguments":{"path":"ignored"}}}));
    assert_eq!(rejected["result"]["isError"], true);
    assert!(!Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .args(["agent-profile", "unexpected"])
        .output()
        .unwrap()
        .status
        .success());
    let aql=c.rpc(json!({"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"atto_query","arguments":{"query":"FROM index.manifest"}}}));
    assert_eq!(aql["result"]["isError"],false);
    let denied=c.rpc(json!({"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"atto_query","arguments":{"query":"DROP TABLE units"}}}));
    assert_eq!(denied["result"]["isError"],true);
    let r = c.rpc(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"atto_index_paths","arguments":{"to":"src/pay.atto:7"}}}));
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(
        r["result"]["structuredContent"]["paths"][0]["entry"],
        "main"
    );
    assert!(
        !names.contains(&"atto_index_query"),
        "arbitrary SQL must not be advertised"
    );
    let bad = c.rpc(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"atto_index_query","arguments":{"sql":"DROP TABLE units"}}}));
    assert_eq!(bad["result"]["isError"], true);
    let direct = c.rpc(json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"atto_index_resolve","arguments":{"target":"main","limit":50}}}));
    let aql = c.rpc(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"execute_aql","arguments":{"query":"call atto_index_resolve\ntarget = \"main\""}}}));
    assert_eq!(direct["result"]["isError"],false);
    assert_eq!(aql["result"],direct["result"]);
    let bad = c.rpc(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"execute_aql","arguments":{"query":"call atto_index_query"}}}));
    assert_eq!(bad["result"]["isError"],true);
    drop(c);
    child.wait().unwrap();
    let _ = std::fs::remove_file(&db);
}


#[test]
fn agent_discovery_needs_no_database_even_with_refresh_enabled() {
    let root = std::env::temp_dir().join(format!("atto-agent-profile-missing-{}", std::process::id()));
    assert!(!root.exists(), "test root must not exist");
    let db = root.join("missing.sqlite");
    let mut child = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .args(["serve", "--mcp", "--auto-refresh", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db)
        .arg("--attoc")
        .arg(root.join("missing-compiler"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut c = Client {
        stdin: child.stdin.take().unwrap(),
        out: BufReader::new(child.stdout.take().unwrap()),
    };
    let profile = c.rpc(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"atto_index_agent_profile","arguments":{}}}));
    assert_eq!(profile["result"]["isError"], false);
    let defaults = profile["result"]["structuredContent"]["contract"]["agent"].as_object().unwrap();
    let entries: Vec<Value> = defaults.iter().map(|(k,v)| json!([k,v])).collect();
    let request = |entries: &[Value]| json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"atto_index_agent_validate","arguments":{"entries":entries}}});
    let report = c.rpc(request(&entries));
    assert_eq!(report["result"]["isError"], false);
    assert_eq!(report["result"]["structuredContent"]["configuration"], "STRICT");
    assert_eq!(report["result"]["structuredContent"]["compliance"], "NOT_VERIFIED");
    let cli = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .arg("agent-validate")
        .arg(serde_json::to_string(&entries).unwrap())
        .output()
        .unwrap();
    assert!(cli.status.success());
    let cli: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(report["result"]["structuredContent"], cli);
    let mut custom = entries.clone();
    custom[0][1] = json!(false);
    let report = c.rpc(request(&custom));
    assert_eq!(report["result"]["structuredContent"]["configuration"], "CUSTOM");
    assert_eq!(report["result"]["structuredContent"]["compliance"], "NOT_VERIFIED");
    let mut duplicate = entries.clone();
    duplicate[0] = entries[1].clone();
    assert_eq!(c.rpc(request(&duplicate))["result"]["isError"], true);
    assert_eq!(c.rpc(request(&entries[..9]))["result"]["isError"], true);
    let bad = c.rpc(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"atto_index_agent_validate","arguments":{"entries":entries,"path":"ignored"}}}));
    assert_eq!(bad["result"]["isError"], true);
    // Raw wire messages are essential: constructing a Value collapses duplicate keys.
    for raw in [
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"atto_index_agent_profile","name":"atto_index_status","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"atto_index_agent_validate","arguments":{"entries":[],"\u0065ntries":[]}}}"#,
    ] {
        writeln!(c.stdin, "{raw}").unwrap();
        let mut line = String::new();
        c.out.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["error"]["code"], -32700);
        assert_eq!(reply["id"], Value::Null);
    }
    let unknown = c.rpc(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"unknown","arguments":{}}}));
    assert_eq!(unknown["result"]["isError"], true);
    let ping = c.rpc(json!({"jsonrpc":"2.0","id":7,"method":"ping"}));
    assert_eq!(ping["result"], json!({}));
    drop(c);
    assert!(child.wait().unwrap().success());
    assert!(!root.exists(), "discovery must not open/create DB or refresh source");
}
