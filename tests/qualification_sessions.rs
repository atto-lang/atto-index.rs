//! Differential checks for the common read-only MCP contract over real stdio.
use serde_json::{json,Value};
use std::io::{BufRead,BufReader,Write};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

struct Managed(Child);
impl Drop for Managed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn exercise(label:&str, mut command: Command, tool:&str, mut seed:u64, rounds:usize) {
    let mut child = Managed(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
    let input = child.0.stdin.as_mut().unwrap();
    let mut output = BufReader::new(child.0.stdout.take().unwrap());
    let mut line = String::new();
    let mut exchange = |raw:&str| -> Value {
        writeln!(input,"{raw}").unwrap();
        input.flush().unwrap();
        line.clear();
        assert!(output.read_line(&mut line).unwrap()>0,"{tool} closed stdout");
        let reply:Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["jsonrpc"],"2.0");
        assert_ne!(reply.get("result").is_some(),reply.get("error").is_some());
        reply
    };
    let hello = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "clientInfo":{"name":"verification","version":"1"},"capabilities":{},"protocolVersion":"2025-06-18"}});
    let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    let ping = json!({"jsonrpc":"2.0","id":3,"method":"ping"});
    assert_eq!(exchange(&format!("{ready}\n{list}"))["error"]["code"],-32002);
    assert!(exchange(&hello.to_string())["result"]["capabilities"]["tools"].is_object());
    let mut times = Vec::new();
    for i in 0..rounds {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let id = if seed & 1 == 0 {json!(i+10)} else {json!(format!("λ-{seed}"))};
        if i < rounds/2 {
            let nested = format!(r#"{{"key{seed}":true,"\u006bey{seed}":false}}"#);
            let depth = (seed%32) as usize;
            let frame = format!(r#"{{"jsonrpc":"2.0","method":"notifications/initialized","params":{{"_meta":{{"items":{}{}{} }} }} }}"#,
                "[".repeat(depth),nested,"]".repeat(depth));
            let bad = exchange(&frame);
            assert_eq!(bad["error"]["code"],-32700,"{tool} case {i}");
            assert_eq!(exchange(&list.to_string())["error"]["code"],-32002);
        } else {
            if i==rounds/2 {
                let catalog = exchange(&format!("{ready}\n{list}"));
                assert!(catalog["result"]["tools"].as_array().unwrap().iter().any(|t|t["name"]==tool));
                assert!(exchange(&hello.to_string()).get("error").is_some());
            }
            let call = if seed%4==0 {
                json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":{}}})
            } else {
                let mut p = ping.clone();
                p["id"] = id.clone();
                p["params"] = json!({"_meta":{"trace":seed}});
                p
            };
            let raw = call.to_string();
            let start = Instant::now();
            let reply = exchange(&raw);
            times.push(start.elapsed().as_micros());
            assert_eq!(reply["id"],id,"{tool} case {i}");
            assert!(reply["result"].is_object(),"{tool} case {i} {reply}");
            if seed%4==0 { assert_ne!(reply["result"]["isError"],true,"{tool} {reply}"); }
        }
    }
    times.sort_unstable();
    println!("ATTO_MCP {}",json!({"server":label,"tool":tool,"samples":times.len(),
        "p50_us":times[times.len()/2],"p95_us":times[times.len()*95/100],"p99_us":times[times.len()*99/100]}));
}

#[test]
#[ignore = "requires pinned companion binaries"]
fn differential_sessions() {
    let seed = std::env::var("ATTO_SEED").unwrap().parse().unwrap();
    let rounds = if std::env::var("ATTO_SCALE").as_deref()==Ok("large") {8192} else {512};
    let index = env!("CARGO_BIN_EXE_atto-index");
    let root = std::env::temp_dir().join(format!("atto-session-{}",std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let db = root.join(".atto/index/static.sqlite");
    drop(atto_index::store::Store::open(&db).unwrap());
    let mut direct = Command::new(index);
    direct.args(["serve","--mcp","--db"]).arg(&db);
    exercise("index",direct,"atto_index_status",seed,rounds);
    let mut proxy = Command::new(std::env::var_os("ATTO_PROXY").unwrap());
    proxy.arg("--index").arg(index).arg("--index-root").arg(&root);
    exercise("proxy",proxy,"atto_index_status",seed,rounds);
    std::fs::remove_dir_all(root).unwrap();
    let debug = std::env::var_os("ATTO_DEBUG_BIN").unwrap();
    let mut demo = Managed(Command::new(&debug).args(["demo-target","--listen","tcp:127.0.0.1:0",
        "--instance","test","--duration","300"]).stdout(Stdio::piped()).spawn().unwrap());
    let mut endpoint = String::new();
    BufReader::new(demo.0.stdout.take().unwrap()).read_line(&mut endpoint).unwrap();
    let mut server = Command::new(debug);
    server.arg("mcp").arg(endpoint.trim().strip_prefix("ATTO_DEBUG_LISTENING ").unwrap());
    exercise("debugger",server,"debug_info",seed,rounds);
}
