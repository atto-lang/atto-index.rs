//! Read-only, local stdio MCP adapter. No arbitrary SQL, shell, or file tools.
use crate::{Direction, Index, Result};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const MAX_LINE: usize = 65536;
fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn ok(id: Value, result: Value) -> Value { json!({"jsonrpc":"2.0","id":id,"result":result}) }
fn strarg<'a>(a:&'a Value, name:&str)->Result<&'a str> {
    a.get(name).and_then(Value::as_str).ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,format!("missing string: {name}")).into())
}
fn num(a:&Value,name:&str,default:usize,max:usize)->Result<usize> {
    match a.get(name) {
        None=>Ok(default),
        Some(v)=>v.as_u64().filter(|n|*n>=1 && *n<=max as u64).map(|n|n as usize)
            .ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,format!("invalid {name}")).into()),
    }
}
fn boolean(a:&Value,name:&str)->Result<bool> {
    match a.get(name) {
        None=>Ok(false),
        Some(v)=>v.as_bool().ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,format!("invalid {name}")).into()),
    }
}
fn tools()->Value {
    json!({"tools":[
        {"name":"index_coverage_manifest","description":"Fingerprint current declared static manifest for coverage map binding; not source attestation.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"index_coverage_gaps","description":"Uncovered declared coverage sites with matching static nodes for one exact map; runtime DB must be configured at server startup.","inputSchema":{"type":"object","properties":{"map_id":{"type":"string"},"after":{"type":"integer","minimum":-1},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["map_id"],"additionalProperties":false}},
        {"name":"index_status","description":"Committed index configuration and generation; not a source freshness proof.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"index_freshness","description":"Compare the index to a complete caller-supplied compiler manifest. Does not independently scan source.","inputSchema":{"type":"object","properties":{"config":{"type":"string"},"units":{"type":"array","maxItems":10000,"items":{"type":"object","properties":{"target":{"type":"string"},"fingerprint":{"type":"string"}},"required":["target","fingerprint"],"additionalProperties":false}}},"required":["config","units"],"additionalProperties":false}},
        {"name":"index_find","description":"Resolve exact name to candidate semantic IDs; names may be ambiguous.","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["name"],"additionalProperties":false}},
        {"name":"index_related","description":"Discover transitive relationships and evidence, independent of names; reverse follows incoming edges.","inputSchema":{"type":"object","properties":{"root":{"type":"string"},"kind":{"type":"string","description":"Edge kind or empty for all"},"depth":{"type":"integer","minimum":1,"maximum":16},"limit":{"type":"integer","minimum":1,"maximum":500},"reverse":{"type":"boolean"}},"required":["root","kind"],"additionalProperties":false}},
        {"name":"index_slice","description":"Bounded semantic neighborhood across explicitly selected compiler relationships; returns nodes, edges, certainty and evidence, not execution proof.","inputSchema":{"type":"object","properties":{"root":{"type":"string"},"kinds":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":16},"direction":{"type":"string","enum":["forward","backward","both"]},"depth":{"type":"integer","minimum":1,"maximum":16},"max_nodes":{"type":"integer","minimum":1,"maximum":500},"edge_budget":{"type":"integer","minimum":1,"maximum":5000}},"required":["root","kinds","direction"],"additionalProperties":false}},
        {"name":"index_paths","description":"Bounded structural paths, not feasibility proofs. Empty results do not prove unreachability.","inputSchema":{"type":"object","properties":{"from":{"type":"string"},"to":{"type":"string"},"kind":{"type":"string"},"depth":{"type":"integer","minimum":1,"maximum":16},"budget":{"type":"integer","minimum":1,"maximum":5000},"reverse":{"type":"boolean"}},"required":["from","to","kind"],"additionalProperties":false}}
    ]})
}
fn call(index:&mut Index, name:&str, a:&Value)->Result<Value> {
    if !a.is_object() {return Err(io::Error::new(io::ErrorKind::InvalidInput,"arguments must be object").into());}
    let allowed:&[&str]=match name {
        "index_coverage_manifest"=>&[],
        "index_coverage_gaps"=>&["map_id","after","limit"],
        "index_status"=>&[],
        "index_freshness"=>&["config","units"],
        "index_find"=>&["name","limit"],
        "index_related"=>&["root","kind","depth","limit","reverse"],
        "index_slice"=>&["root","kinds","direction","depth","max_nodes","edge_budget"],
        "index_paths"=>&["from","to","kind","depth","budget","reverse"],
        _=>return Err(io::Error::new(io::ErrorKind::InvalidInput,"unknown tool").into()),
    };
    if a.as_object().unwrap().keys().any(|k|!allowed.contains(&k.as_str())) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput,"unknown argument").into());
    }
    Ok(match name {
        "index_coverage_manifest"=>json!({"static_manifest_sha256":index.coverage_manifest()?}),
        "index_coverage_gaps"=>index.coverage_gaps(strarg(a,"map_id")?,match a.get("after"){
            None=>-1,Some(v)=>v.as_i64().ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,"invalid after"))?,
        },num(a,"limit",30,100)? as u32)?,
        "index_status"=>serde_json::to_value(index.status()?)?,
        "index_freshness"=>{
            let manifest:crate::Manifest=serde_json::from_value(a.clone())?;
            if manifest.units.len()>10000 { return Err(io::Error::new(io::ErrorKind::InvalidInput,"manifest budget exceeded").into()); }
            serde_json::to_value(index.freshness(&manifest)?)?
        },
        "index_find"=>serde_json::to_value(index.find_snapshot(strarg(a,"name")?,num(a,"limit",30,100)? as u32)?)?,
        "index_related"=>serde_json::to_value(index.related(strarg(a,"root")?,strarg(a,"kind")?,num(a,"depth",4,16)?,num(a,"limit",100,500)?,boolean(a,"reverse")?)?)?,
        "index_slice"=>{
            let kinds:Vec<String>=serde_json::from_value(a.get("kinds").cloned().unwrap_or(Value::Null))?;
            let direction:Direction=serde_json::from_value(a.get("direction").cloned().unwrap_or(Value::Null))?;
            serde_json::to_value(index.graph_slice(strarg(a,"root")?,&kinds,direction,
                num(a,"depth",4,16)?,num(a,"max_nodes",100,500)?,num(a,"edge_budget",1000,5000)?)?)?
        },
        "index_paths"=>serde_json::to_value(index.paths(strarg(a,"from")?,strarg(a,"to")?,strarg(a,"kind")?,num(a,"depth",8,16)?,num(a,"budget",1000,5000)?,boolean(a,"reverse")?)?)?,
        _=>unreachable!(),
    })
}
pub fn dispatch(index:&mut Index, request:Value)->Option<Value> {
    let id=request.get("id").cloned();
    if request.get("jsonrpc").and_then(Value::as_str)!=Some("2.0") || request.get("method").and_then(Value::as_str).is_none() {
        return Some(error(id.unwrap_or(Value::Null),-32600,"invalid request"));
    }
    let id=id?; // notifications have no response
    if !id.is_string() && !id.is_number() { return Some(error(Value::Null,-32600,"invalid request id")); }
    let method=request["method"].as_str().unwrap();
    Some(match method {
        "initialize"=>ok(id,json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"atto-index","version":env!("CARGO_PKG_VERSION")}})),
        "ping"=>ok(id,json!({})),
        "tools/list"=>ok(id,tools()),
        "tools/call"=>{
            let p=&request["params"];
            let empty=json!({});
            match p.get("name").and_then(Value::as_str) {
                None=>error(id,-32602,"missing tool name"),
                Some(name)=>match call(index,name,p.get("arguments").unwrap_or(&empty)) {
                    Ok(v)=>{
                        let content=v.to_string();
                        // Fail explicitly instead of silently clipping JSON evidence.
                        if content.len()>262144 {
                            ok(id,json!({"isError":true,"content":[{"type":"text","text":"response too large; reduce query budget"}]}))
                        } else {ok(id,json!({"content":[{"type":"text","text":content}]}))}
                    },
                    Err(e)=>ok(id,json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]})),
                }
            }
        },
        _=>error(id,-32601,"unknown method"),
    })
}
pub fn serve(index:&mut Index)->Result<()> {
    let stdin=io::stdin();
    let mut input=stdin.lock();
    let stdout=io::stdout();
    let mut output=stdout.lock();
    loop {
        let mut line=Vec::new();
        loop {
            let buf=input.fill_buf()?;
            if buf.is_empty() {return Ok(());}
            let end=buf.iter().position(|b|*b==b'\n');
            let n=end.map_or(buf.len(),|i|i+1);
            if line.len()+n>MAX_LINE {return Err(io::Error::new(io::ErrorKind::InvalidData,"MCP message too large").into());}
            line.extend_from_slice(&buf[..n]);
            input.consume(n);
            if end.is_some(){break;}
        }
        let response=match serde_json::from_slice::<Value>(&line) {
            Ok(req)=>dispatch(index,req),
            Err(_)=>Some(error(Value::Null,-32700,"parse error")),
        };
        if let Some(resp)=response {
            serde_json::to_writer(&mut output,&resp)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}
