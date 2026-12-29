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
    // Direct typed calls (the CLI entry), both AQL adapters, and stdio use
    // the same leaf budget owner. Exercise repeat calls and parse recovery.
    let store = atto_index::store::Store::open_readonly(&db).unwrap();
    let expected = atto_index::mcp::call_tool(&store, None, "atto_index_resolve",
        &json!({"target":"main","limit":50})).unwrap();
    let legacy = atto_index::mcp::call_tool(&store, None, "execute_aql",
        &json!({"query":"call atto_index_resolve\ntarget = \"main\""})).unwrap();
    assert_eq!(legacy, expected);
    let preview = "FROM index.symbol WHERE target eq \"main\" LIMIT 50";
    assert_eq!(atto_index::web_queries::query(&store, preview).unwrap(), expected);
    assert!(atto_index::web_queries::query(&store, "not a query").is_err());
    assert_eq!(atto_index::web_queries::query(&store, preview).unwrap(), expected);
    drop(store);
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
    // Premature notifications and tool requests must not authorize dispatch.
    c.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let early = c.rpc(json!({"jsonrpc":"2.0","id":100,"method":"tools/list"}));
    assert_eq!(early["id"], 100);
    assert_eq!(early["error"]["code"], -32002);
    let invalid = c.rpc(json!({"jsonrpc":"2.0","id":101,"method":"initialize","params":{}}));
    assert_eq!(invalid["error"]["code"], -32602);
    let init = c.rpc(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "atto-index");
    // Verify framing and identifier correlation on the real stdio transport.
    let long_id = json!("é\n\\".repeat(8_000));
    c.send(json!({"jsonrpc":"2.0","id":long_id,"method":"ping"}));
    let mut frame = String::new();
    c.out.read_line(&mut frame).unwrap();
    assert!(frame.len() <= 256 * 1024);
    assert!(frame.ends_with('\n'));
    let parsed: Value = serde_json::from_str(&frame).unwrap();
    assert_eq!(parsed["id"], long_id);
    assert_eq!(parsed["result"], json!({}));

    let early = c.rpc(json!({"jsonrpc":"2.0","id":102,"method":"tools/list"}));
    assert_eq!(early["error"]["code"], -32002);
    let repeated = c.rpc(json!({"jsonrpc":"2.0","id":103,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}));
    assert_eq!(repeated["error"]["code"], -32600);
    // Requests carrying notification method names cannot advance the handshake.
    let bad_notification = c.rpc(json!({"jsonrpc":"2.0","id":104,"method":"notifications/initialized"}));
    assert_eq!(bad_notification["error"]["code"], -32600);
    let early = c.rpc(json!({"jsonrpc":"2.0","id":105,"method":"tools/list"}));
    assert_eq!(early["error"]["code"], -32002);
    c.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"})); // no reply expected
    let tools = c.rpc(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(tools["id"], 2, "a notification must not produce a response");
    let invalid_params = c.rpc(json!({"jsonrpc":"2.0","id":106,"method":"tools/list","params":[]}));
    assert_eq!(invalid_params["error"]["code"], -32602);
    let invalid_id = c.rpc(json!({"jsonrpc":"2.0","id":1.5,"method":"ping"}));
    assert_eq!(invalid_id["id"], Value::Null);
    assert_eq!(invalid_id["error"]["code"], -32600);
    let ping = c.rpc(json!({"jsonrpc":"2.0","id":107,"method":"ping"}));
    assert_eq!(ping["result"], json!({}));
    // Duplicate member rejection must apply before JSON-RPC dispatch.
    for invalid in [
        r#"{"jsonrpc":"2.0","id":108,"id":109,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":108,"method":"ping","params":{"x":0,"\u0078":1}}"#,
    ] {
        writeln!(c.stdin, "{invalid}").unwrap();
        let mut frame = String::new();
        c.out.read_line(&mut frame).unwrap();
        let error: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(error["id"], Value::Null);
        assert_eq!(error["error"]["code"], -32700);
    }
    let ping = c.rpc(json!({"jsonrpc":"2.0","id":110,"method":"ping"}));
    assert_eq!(ping["id"], 110);
    assert_eq!(ping["result"], json!({}));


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
    assert_eq!(aql["result"]["isError"], false);
    let denied=c.rpc(json!({"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"atto_query","arguments":{"query":"DROP TABLE units"}}}));
    assert_eq!(denied["result"]["isError"], true);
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
    assert_eq!(direct["result"]["isError"], false);
    assert_eq!(aql["result"], direct["result"]);
    let bad = c.rpc(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"execute_aql","arguments":{"query":"call atto_index_query"}}}));
    assert_eq!(bad["result"]["isError"], true);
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
    let init = c.rpc(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "atto-index");
    c.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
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
    // Authored producer-shaped wire fixture; not a compiler execution receipt.
    use sha2::{Digest, Sha256};
    let source = "/* é */ pub fnc main() -> infer { return 42; }";
    let identity = json!({
        "unit":"main.atto","source_sha256":format!("{:x}",Sha256::digest(source.as_bytes())),
        "compiler":"atto-rs","compiler_git_sha":"a".repeat(40),
        "config_sha256":"b".repeat(64),"snapshot_sha256":"c".repeat(64)
    });
    let start = source.find("->").unwrap();
    let end = source.find("infer").unwrap() + 5;
    let request = json!({"expected":identity.clone(),"source":source,"report":{
        "schema":"atto-return-clause-facts-pilot-v1","identity":identity,
        "outcome":"accepted","facts":[{
            "owner_id":"unit:6d61696e2e6174746f/fn/6d61696e","owner_kind":"callable",
            "declared_type_id":null,"resolved_type_id":"type:int","spelling":"named-infer-arrow",
            "clause_span":{"start":start,"end":end},
            "body_span":{"start":source.find('{').unwrap(),"end":source.len()},
            "return_destination":"CALLABLE_RETURN","carrier_type_id":null,
            "effects":"UNKNOWN","ownership":"UNKNOWN"
        }]
    }});
    let listed = c.rpc(json!({"jsonrpc":"2.0","id":40,"method":"tools/list"}));
    let tool = listed["result"]["tools"].as_array().unwrap().iter()
        .find(|t| t["name"] == "atto_index_agent_return_clauses").unwrap();
    assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    let call = |args: &Value| json!({"jsonrpc":"2.0","id":41,"method":"tools/call",
        "params":{"name":"atto_index_agent_return_clauses","arguments":args}});
    let result = c.rpc(call(&request));
    assert_eq!(result["result"]["isError"], false);
    let cli = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .arg("agent-return-clauses").arg(request.to_string()).output().unwrap();
    assert!(cli.status.success(), "{:?}", cli.stderr);
    let cli: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(result["result"]["structuredContent"], cli);
    assert_eq!(cli["fact_count"], 1);
    assert_eq!(cli["compliance"], "NOT_VERIFIED");
    for key in ["producer_authenticated","can_apply_edits","can_skip_tests","merge_eligible"] {
        assert_eq!(cli[key], false);
    }
    for (field, value) in [
        ("owner_id", json!("unit:6f74686572/fn/6d61696e")),
        ("resolved_type_id", Value::Null),
        ("return_destination", json!("ARM_RESULT")),
        ("ownership", json!("PASS")),
    ] {
        let mut bad = request.clone();
        bad["report"]["facts"][0][field] = value;
        assert_eq!(c.rpc(call(&bad))["result"]["isError"], true, "{field}");
        assert!(!Command::new(env!("CARGO_BIN_EXE_atto-index"))
            .arg("agent-return-clauses").arg(bad.to_string()).output().unwrap().status.success());
    }
    let mut stale = request.clone();
    stale["source"] = json!("changed");
    assert_eq!(c.rpc(call(&stale))["result"]["isError"], true);
    let mut extra = request.clone();
    extra["path"] = json!("not-authorized");
    assert_eq!(c.rpc(call(&extra))["result"]["isError"], true);
    let raw = r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"atto_index_agent_return_clauses","arguments":{"source":"x","\u0073ource":"y"}}}"#;
    writeln!(c.stdin, "{raw}").unwrap();
    let mut line = String::new();
    c.out.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["error"]["code"], -32700);
    assert_eq!(c.rpc(call(&request))["result"]["isError"], false);
    assert!(!Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .args(["agent-return-clauses", "{}", "extra"]).output().unwrap().status.success());
    let unknown = c.rpc(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"unknown","arguments":{}}}));
    assert_eq!(unknown["result"]["isError"], true);
    let ping = c.rpc(json!({"jsonrpc":"2.0","id":7,"method":"ping"}));
    assert_eq!(ping["result"], json!({}));
    drop(c);
    assert!(child.wait().unwrap().success());
    assert!(!root.exists(), "discovery must not open/create DB or refresh source");
}
