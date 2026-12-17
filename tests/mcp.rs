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
