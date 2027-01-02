//! Independent stdio sessions on an isolated DB. One writer replaces an actual
//! diagnostic bundle while clients alternate queries. No network services.
#[allow(dead_code)]
mod qualification_context;
use atto_index::{store::Store,ingest};
use serde_json::{Value,json};
use std::{io::{BufReader,Write,BufRead},process::{Child,Command,Stdio,ChildStdout},
    time::{Instant,Duration},thread,sync::{Arc,Barrier},path::{Path,PathBuf}};
struct Scratch(PathBuf);
impl Drop for Scratch {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
struct Client(Child,BufReader<ChildStdout>);
impl Drop for Client {
    fn drop(&mut self){
        drop(self.0.stdin.take());
        for _ in 0..50 {
            if matches!(self.0.try_wait(),Ok(Some(_))) {return;}
            thread::sleep(Duration::from_millis(10));
        }
        let _=self.0.kill();
        let _=self.0.wait();
    }
}
impl Client {
    fn send(&mut self, req:Value) {
        let stdin=self.0.stdin.as_mut().unwrap();
        writeln!(stdin,"{req}").unwrap();
        stdin.flush().unwrap();
    }
    fn call(&mut self,id:usize,method:&str,params:Value)->Value {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        let mut line=String::new();
        assert!(self.1.read_line(&mut line).unwrap()>0);
        let r:Value=serde_json::from_str(&line).unwrap();
        assert_eq!(r["id"],id);
        assert!(r["result"].is_object() && r["result"]["isError"]!=true,"{r}");
        r["result"].clone()
    }
    fn start(proxy:bool,root:&Path,db:&Path)->Self {
        let index=env!("CARGO_BIN_EXE_atto-index");
        let cmd=if proxy {
            let mut c=Command::new(std::env::var_os("ATTO_PROXY").unwrap());
            c.arg("--index").arg(index).arg("--index-root").arg(root);
            c
        }else{
            let mut c=Command::new(index);
            c.args(["serve","--mcp","--db"]).arg(db);
            c
        };
        Self::connect(cmd,root)
    }
    fn connect(mut cmd:Command,root:&Path)->Self {
        let mut child=cmd.current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let reader=BufReader::new(child.stdout.take().unwrap());
        let mut client=Self(child,reader);
        client.call(1,"initialize",json!({"clientInfo":{"name":"qualification","version":"1"},
            "protocolVersion":"2025-06-18","capabilities":{}}));
        client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        client
    }
}
fn write_at(store:&mut Store) -> i64 {
    let g=store.generation().unwrap();
    let code=if g%2==0 {"E_ODD"}else{"E_EVEN"};
    let unit=qualification_context::prepared("sample.atto","Payments",code,0,0);
    let (_,_,after)=ingest::apply_refresh(store,g,&[unit],&[]).unwrap();
    assert_eq!(after,g+1);
    after
}
#[test]
#[ignore="runs with a pinned local proxy and wall clock timeout"]
fn simultaneous_sessions() {
    let dir=std::env::temp_dir().join(format!("atto-clients-{}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let root=Scratch(dir);
    let path=root.0.join(".atto/index/static.sqlite");
    let mut db=Store::open(&path).unwrap();
    let large=std::env::var("ATTO_SCALE").as_deref()==Ok("large");
    let levels:&[usize]=if large {&[16,32,64,128]} else {&[4]};
    let rounds=if large {12usize}else{4};
    for proxy in [false,true] {
        for &clients in levels {
            let base=write_at(&mut db);
            let sessions:Vec<_>=(0..clients).map(|_|Client::start(proxy,&root.0,&path)).collect();
            let gate=Arc::new(Barrier::new(clients+1));
            let handles:Vec<_>=sessions.into_iter().map(|mut c|{
                let gate=gate.clone();
                thread::spawn(move||{
                    let mut last=base;
                    let mut times=Vec::new();
                    gate.wait();
                    for id in 2..rounds+2 {
                        let start=Instant::now();
                        let r=c.call(id,"tools/call",json!({"name":"atto_index_diagnostics",
                            "arguments":{"unit":"sample.atto","line":4}}));
                        times.push(start.elapsed().as_micros());
                        let doc=&r["structuredContent"];
                        let g=doc["generation"].as_i64().unwrap_or_else(||panic!("generation missing {r}"));
                        assert!(g>=last && g<=base+rounds as i64);
                        last=g;
                        assert_eq!(doc["items"][0]["code"],if g%2==1 {"E_ODD"}else{"E_EVEN"});
                        assert_eq!(doc["items"][1]["code"],"E_SHARED");
                    }
                    times
                })
            }).collect();
            gate.wait();
            for _ in 0..rounds {
                thread::sleep(Duration::from_millis(3));
                write_at(&mut db);
            }
            let mut times:Vec<_>=handles.into_iter().flat_map(|h|h.join().unwrap()).collect();
            times.sort_unstable();
            let pct=|p:usize|times[(times.len()*p).div_ceil(100)-1];
            println!("ATTO_CLIENTS {}",json!({"proxy":proxy,"clients":clients,"requests":times.len(),
                "writes":rounds,"p50_us":pct(50),"p95_us":pct(95),"p99_us":pct(99)}));
        }
    }
}

#[test]
#[ignore="requires the explicit proxy server configuration"]
fn incident_via_proxy() {
    let dir=std::env::temp_dir().join(format!("atto-incident-{}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let root=Scratch(dir);
    let path=root.0.join("index.sqlite");
    let runtime=root.0.join("runtime.sqlite");
    let mut db=Store::open(&path).unwrap();
    let map=qualification_context::workspace(&mut db);
    db.conn.execute("VACUUM runtime INTO ?1",[runtime.to_str().unwrap()]).unwrap();
    let args=json!({"map_id":map,"run_id":"fail-Payments","semantic_id":"Payments.atto::receive/site/0"});
    let name="atto_index_incident";
    let expected=atto_index::mcp::call_tool(&db,None,name,&args).unwrap();
    drop(db);
    let mut plain=Client::start(false,&root.0,&path);
    let catalog=plain.call(2,"tools/list",json!({}));
    assert!(!catalog["tools"].as_array().unwrap().iter().any(|t|t["name"]==name));
    drop(plain);
    let servers=json!({"servers":[{"name":"pinned","command":[env!("CARGO_BIN_EXE_atto-index"),
        "serve","--mcp","--db",path,"--attach",format!("runtime={}",runtime.display())],"tools":[name]}]});
    let config=root.0.join("servers.json");
    std::fs::write(&config,servers.to_string()).unwrap();
    let mut command=Command::new(std::env::var_os("ATTO_PROXY").unwrap());
    command.arg("--servers").arg(&config);
    let mut proxy=Client::connect(command,&root.0);
    let reply=proxy.call(2,"tools/call",json!({"name":name,"arguments":args}));
    assert_eq!(reply["structuredContent"],expected);
    println!("ATTO_INCIDENT {}",json!({"proxy":true,"matched":true,"hidden_without_runtime":true}));
}
