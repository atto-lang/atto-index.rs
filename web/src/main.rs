#![forbid(unsafe_code)]
mod server;
use serde_json::json;
use std::path::PathBuf;
#[tokio::main]
async fn main() {
    if let Err(e)=run().await { eprintln!("atto-index-web: {e}"); std::process::exit(1); }
}
async fn run() -> Result<(),String> {
    let args: Vec<_>=std::env::args_os().skip(1).collect();
    if args.is_empty() || args.len()>2 {return Err("usage: atto-index-web DB [PORT]".into());}
    let db=PathBuf::from(&args[0]);
    let port=args.get(1).map(|p|p.to_str().ok_or("invalid port")?.parse::<u16>().map_err(|_|"invalid port")).transpose()?.unwrap_or(7421);
    let schema=json!({"service":"index","version":"aql-v0","examples":json!([{"label":"Resolve main","query":"call atto_index_resolve\ntarget = \"main\""},{"label":"Find callers","query":"call atto_index_callers\ntarget = \"main\"\ndepth = 3"},{"label":"Find references","query":"call atto_index_references\ntarget = \"main\""}])});
    server::serve(port,schema,move |q| {
        let store=atto_index::store::Store::open_readonly(&db)?;
        atto_index::mcp::call_tool(&store,None,"execute_aql",&json!({"query":q}))
    }).await
}
