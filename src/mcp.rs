//! Read-only MCP server over stdio (JSON-RPC 2.0, newline-delimited).
//!
//! `atto-index serve --mcp --db PATH [--root DIR] [--auto-refresh --attoc P]`
//!
//! Tools never modify source code. With `--auto-refresh`, each tool call
//! first runs an incremental `update` (only changed units are recompiled),
//! so answers are never silently stale; otherwise every answer carries the
//! store `snapshot` and `atto_index_status` reports staleness.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::query::Index;
use crate::store::Store;
use crate::Result;

pub struct ServeOptions {
    pub db: PathBuf,
    pub root: Option<PathBuf>,
    pub auto_refresh: bool,
    pub attoc: PathBuf,
    /// Extra databases ATTACHed read-only (e.g. `runtime` = atto-coverage).
    pub attach: Vec<(String, PathBuf)>,
    /// Expose PR analysis only with operator opt-in.
    pub allow_pr: bool,
}

fn s(props: &[(&str, &str, &str)], required: &[&str]) -> Value {
    let mut p = serde_json::Map::new();
    for (name, ty, desc) in props {
        p.insert((*name).into(), json!({"type": ty, "description": desc}));
    }
    json!({"type": "object", "properties": p, "required": required})
}

pub fn tools() -> Value {
    const T: &str = "Target: a function qname (`process`), `fn#binding` (`process#payable`), a binding name, `Owner.field`, a `file.atto:LINE` location, or a qualified key from an earlier answer.";
    json!([
        crate::error_query::tool(),
        {"name":"execute_aql","description":"Execute bounded typed AQL v0; no SQL","inputSchema":{"type":"object","properties":{"query":{"type":"string","maxLength":8192}},"required":["query"],"additionalProperties":false}},
        {"name":"atto_index_resolve","description":format!("Resolve a name or source location to indexed entities (functions, bindings, fields); for a location also returns the enclosing function, its branch conditions and bindings used on that line. {T}"),
         "inputSchema": s(&[("target","string","entity or location"),("limit","integer","max matches (default 20)")], &["target"])},
        {"name":"atto_index_describe","description":"Signature, params, locals, callers, callees, branches, coverage gaps and source of a function; or a binding's type, references and direct flows.",
         "inputSchema": s(&[("target","string",T)], &["target"])},
        {"name":"atto_index_references","description":"Compiler-resolved reads/writes of a binding or field (shadowing-exact, not text matches), or call sites of a function, each with its branch conditions.",
         "inputSchema": s(&[("target","string",T),("limit","integer","default 100")], &["target"])},
        {"name":"atto_index_callers","description":"Transitive callers (including actor senders) with call-site conditions.",
         "inputSchema": s(&[("target","string",T),("depth","integer","default 3"),("limit","integer","default 200")], &["target"])},
        {"name":"atto_index_callees","description":"Transitive callees, builtins, spawns and sends.",
         "inputSchema": s(&[("target","string",T),("depth","integer","default 3"),("limit","integer","default 200")], &["target"])},
        {"name":"atto_index_paths","description":"Reverse execution paths from entry points (main, functions with no callers, or `from`) to a location/function: call sequence, every branch condition required along the way (including negated earlier arms), and structural feasibility; opposite-text hints are not proofs. Use this when a line was hit unexpectedly or an error came from somewhere.",
         "inputSchema": s(&[("to","string","file.atto:LINE or function"),("from","string","optional entry function"),("avoid","array","function qnames the path must not pass through"),("max_paths","integer","default 10"),("max_depth","integer","default 30")], &["to"])},
        {"name":"atto_index_conditions","description":"Intraprocedural branch conditions that must hold to reach a line.",
         "inputSchema": s(&[("at","string","file.atto:LINE")], &["at"])},
        {"name":"atto_index_related","description":"Value lineage independent of names: origins (up), descendants (down) or both, across function and actor boundaries (copy/move/borrow/derive/argument/return/send). Each result labels DIRECT_FLOW, RETURN_FLOW or DERIVED; none proves value equality.",
         "inputSchema": s(&[("target","string",T),("direction","string","up | down | both (default both)"),("max_depth","integer","default 12"),("limit","integer","default 100")], &["target"])},
        {"name":"atto_index_observed_slice","description":"Coverage-constrained static slice: the slice from a line, with every statement labelled OBSERVED / NOT_OBSERVED / UNKNOWN from runtime evidence of maps bound to this index's manifest (needs --attach runtime=...). NOT_OBSERVED is not unreachable.",
         "inputSchema": s(&[("at","string","file.atto:LINE"),("direction","string","backward | forward (default backward)"),("max_depth","integer","default 12"),("limit","integer","default 200")], &["at"])},
        {"name":"atto_index_explain_non_execution","description":"Why didn't this line run in the observed tests? Reports the line's evidence, whether its function was entered, the guard chain with which guarded regions ever ran, the first blocking guard (a condition never satisfied in the observed runs), and call sites when the function was never entered. Needs --attach runtime=....",
         "inputSchema": s(&[("at","string","file.atto:LINE")], &["at"])},
        {"name":"atto_index_slice","description":"Program slice from a line: backward = values and conditions that influence it; forward = values and statements it influences (data + control dependence).",
         "inputSchema": s(&[("at","string","file.atto:LINE"),("direction","string","backward | forward (default backward)"),("max_depth","integer","default 12"),("limit","integer","default 200")], &["at"])},
        {"name":"atto_index_effects","description":"Direct and transitive effects of a function (io, suspension, actor spawn/send) with the call chain that causes each.",
         "inputSchema": s(&[("target","string",T),("depth","integer","default 8")], &["target"])},
        {"name":"atto_index_actors","description":"Actors: handlers, who spawns them, who sends to them (and what payload bindings), what they send, state fields read/written.",
         "inputSchema": s(&[("name","string","optional actor name")], &[])},
        {"name":"atto_index_impact","description":"What may break if this changes: transitive callers and downstream values.",
         "inputSchema": s(&[("target","string",T),("depth","integer","default 4"),("limit","integer","default 200")], &["target"])},
        {"name":"atto_index_context","description":"One-call, token-budgeted context package for a task: bug | refactor | memory | perf | general.",
         "inputSchema": s(&[("target","string",T),("task","string","bug | refactor | memory | perf | general"),("max_tokens","integer","default 6000")], &["target"])},
        {"name":"atto_index_coverage_manifest","description":"Declared static manifest fingerprint for the compiler-native facts v1 profile.","inputSchema":s(&[],&[])},
        {"name":"atto_index_coverage_maps","description":"List coverage maps in the operator-attached runtime database and compare declared static manifests.","inputSchema":s(&[("after","string","map ID cursor"),("limit","integer","1..100")],&[])},
        {"name":"atto_index_coverage_gaps","description":"Find unhit or unasserted critical sites for an exact map with matching static manifest.","inputSchema":s(&[("map_id","string","exact map ID"),("after","integer","ordinal cursor, default -1"),("limit","integer","1..100")],&["map_id"])},
        {"name":"atto_index_coverage_links","description":"Inspect declared site identities, including covered sites, against an exact matching static manifest.","inputSchema":s(&[("map_id","string","exact map ID"),("after","integer","ordinal cursor, default -1"),("limit","integer","1..100")],&["map_id"])},
        {"name":"atto_index_fault_localization","description":"Rank exact-map runtime sites by Ochiai statistical association with failing tests; includes failed diagnostic receipts, never causation or release qualification.","inputSchema":s(&[("map_id","string","exact map ID"),("limit","integer","1..100")],&["map_id"])},
        {"name":"atto_index_site_test_evidence","description":"Per-run hits, outcomes and eligible assertion evidence for an exact semantic site; null count is not proof of non-execution.","inputSchema":s(&[("map_id","string","exact map ID"),("semantic_id","string","exact semantic site ID"),("after","string","run ID cursor"),("limit","integer","1..100")],&["map_id","semantic_id"])},
        {"name":"atto_index_differential_slice","description":"Compare two complete same-map run receipts on a shared backward static slice; preserve unknown and unobserved sites. No causal or temporal inference.","inputSchema":s(&[("map_id","string","exact map ID"),("left_run","string","left run ID"),("right_run","string","right run ID"),("semantic_id","string","exact seed site ID"),("depth","integer","1..8"),("limit","integer","1..50")],&["map_id","left_run","right_run","semantic_id"])},
        {"name":"atto_index_coverage_slice","description":"Backward static slice from exact region/error site; annotate co-located compiler keys with exact-run coverage, retaining unknown dependencies.","inputSchema":s(&[("map_id","string","exact map ID"),("run_id","string","exact complete run ID"),("semantic_id","string","exact seed site ID"),("depth","integer","1..8"),("limit","integer","1..50")],&["map_id","run_id","semantic_id"])},
        {"name":"atto_index_investigate_failure_auto","description":"Automatically rank observed mapped seeds for an exact failed run and return bounded deduplicated static investigation context; diagnostic association only.","inputSchema":s(&[("map_id","string","exact map ID"),("run_id","string","failed run ID"),("max_seeds","integer","1..5"),("depth","integer","1..8"),("limit","integer","1..50"),("max_bytes","integer","4096..262144 serialized JSON bytes")],&["map_id","run_id"])},
        {"name":"atto_index_investigate_failure","description":"Seeded failure investigation: failed exact run, observed region/error site, static backward slice, runtime annotations and raw seed assertions; not a causal trace.","inputSchema":s(&[("map_id","string","exact map ID"),("run_id","string","failed run ID"),("semantic_id","string","observed seed site ID"),("depth","integer","1..8"),("limit","integer","1..50")],&["map_id","run_id","semantic_id"])},
        {"name":"atto_index_contract_inventory","description":"Review pinned test/site/contract obligations; optionally require scoped content-bound receipts. Diagnostic only.","inputSchema":{"type":"object","additionalProperties":false,"required":["map_id","snapshot_id","static_manifest_sha256","obligations"],"properties":{"map_id":{"type":"string","pattern":"^[0-9a-f]{64}$"},"snapshot_id":{"type":"string","pattern":"^[0-9a-f]{64}$"},"static_manifest_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"obligations":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["semantic_id","test_id","contract_id"],"properties":{"semantic_id":{"type":"string","minLength":1,"maxLength":512},"test_id":{"type":"string","minLength":1,"maxLength":512},"contract_id":{"type":"string","minLength":1,"maxLength":512}}}},"content_binding":{"type":"object","additionalProperties":false,"required":["source_tree","artifact_sha256","inventory_sha256","tests"],"properties":{"source_tree":{"type":"string","pattern":"^([0-9a-f]{40}|[0-9a-f]{64})$"},"artifact_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"inventory_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"tests":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["test_id","test_sha256"],"properties":{"test_id":{"type":"string","pattern":"^[A-Za-z0-9_.:/-]{1,512}$"},"test_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}}}}}}}}},
        {"name":"atto_index_contract_evidence","description":"Check a specific declared test/site/contract receipt; distinguishes missing, duplicate, invalid, not observed and observed without the named assertion. Not a proof.","inputSchema":s(&[("map_id","string","exact map ID"),("semantic_id","string","exact site ID"),("test_id","string","expected test ID"),("contract_id","string","expected contract ID")],&["map_id","semantic_id","test_id","contract_id"])},
        {"name":"atto_index_compare_runs","description":"Compare exact same-map complete loss-free unsaturated run receipts; returns differing site counters, not temporal divergence or causal paths.","inputSchema":s(&[("map_id","string","exact map ID"),("left_run","string","left run ID"),("right_run","string","right run ID"),("after","integer","ordinal cursor"),("limit","integer","1..100")],&["map_id","left_run","right_run"])},
        {"name":"atto_query","description":"Read-only AQL preview","inputSchema":s(&[("query","string","AQL query")],&["query"])},
        {"name":"atto_index_status","description":"Index freshness (stale/unindexed files when a root is known), rejected units, counts, compilers.",
         "inputSchema": s(&[], &[])},
    ])
}

fn num(a: &Value, k: &str, d: usize) -> usize {
    a.get(k)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(d)
}
fn text<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string argument '{k}'"))
}

pub fn call_tool(
    store: &Store,
    root: Option<&std::path::Path>,
    name: &str,
    a: &Value,
) -> Result<Value> {
    // Error flow owns its read transaction and must not nest it.
    if name == crate::error_query::TOOL {
        return crate::error_query::query(store,a);
    }
    if name == "execute_aql" {
        let q=crate::aql::parse(crate::aql::Service::Index,crate::aql::query_text(a)?)?;
        return call_tool(store,root,&q.name,&q.args);
    }
    if name == "atto_query" {
        if a.as_object().map(|o| o.len()) != Some(1) {
            return Err("expected only query".into());
        }
        return crate::web_queries::query(store, text(a, "query")?);
    }
    // Coverage helpers already own their complete multi-database read transaction.
    if matches!(name,"atto_index_coverage_manifest"|"atto_index_coverage_maps"|"atto_index_coverage_gaps"|"atto_index_coverage_links"|"atto_index_fault_localization"|"atto_index_site_test_evidence"|"atto_index_compare_runs"|"atto_index_contract_inventory"|"atto_index_contract_evidence"|"atto_index_coverage_slice"|"atto_index_investigate_failure"|"atto_index_investigate_failure_auto"|"atto_index_differential_slice") {
        return call_tool_snapshot(store,root,name,a);
    }
    store.read_snapshot(|store| call_tool_snapshot(store,root,name,a))
}
fn call_tool_snapshot(store:&Store,root:Option<&std::path::Path>,name:&str,a:&Value)->Result<Value>{
    let ix = Index::new(&store.conn);
    match name {
        "atto_index_resolve" => ix.resolve_tool(text(a, "target")?, num(a, "limit", 20)),
        "atto_index_describe" => ix.describe(text(a, "target")?),
        "atto_index_references" => ix.references(text(a, "target")?, num(a, "limit", 100)),
        "atto_index_callers" => ix.call_tree(
            text(a, "target")?,
            true,
            num(a, "depth", 3),
            num(a, "limit", 200),
        ),
        "atto_index_callees" => ix.call_tree(
            text(a, "target")?,
            false,
            num(a, "depth", 3),
            num(a, "limit", 200),
        ),
        "atto_index_paths" => {
            let avoid: Vec<String> = a
                .get("avoid")
                .and_then(Value::as_array)
                .map(|v| {
                    v.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            ix.paths(
                text(a, "to")?,
                a.get("from").and_then(Value::as_str),
                &avoid,
                num(a, "max_paths", 10),
                num(a, "max_depth", 30),
            )
        }
        "atto_index_conditions" => ix.conditions(text(a, "at")?),
        "atto_index_related" => ix.related(
            text(a, "target")?,
            a.get("direction").and_then(Value::as_str).unwrap_or("both"),
            num(a, "max_depth", 12),
            num(a, "limit", 100),
        ),
        "atto_index_slice" => ix.slice(
            text(a, "at")?,
            a.get("direction").and_then(Value::as_str) != Some("forward"),
            num(a, "max_depth", 12),
            num(a, "limit", 200),
        ),
        "atto_index_observed_slice" => ix.observed_slice(
            text(a, "at")?,
            a.get("direction").and_then(Value::as_str) != Some("forward"),
            num(a, "max_depth", 12),
            num(a, "limit", 200),
        ),
        "atto_index_explain_non_execution" => ix.explain_non_execution(text(a, "at")?),
        "atto_index_effects" => ix.effects(text(a, "target")?, num(a, "depth", 8)),
        "atto_index_actors" => ix.actors(a.get("name").and_then(Value::as_str)),
        "atto_index_impact" => {
            ix.impact(text(a, "target")?, num(a, "depth", 4), num(a, "limit", 200))
        }
        "atto_index_context" => ix.context(
            text(a, "target")?,
            a.get("task").and_then(Value::as_str).unwrap_or("general"),
            num(a, "max_tokens", 6000),
        ),
        "atto_index_investigate_failure_auto" => {
            let obj=a.as_object().ok_or("arguments must be object")?;
            if obj.keys().any(|k|!["map_id","run_id","max_seeds","depth","limit","max_bytes"].contains(&k.as_str())){return Err("unknown automatic investigation argument".into());}
            let bounded=|key:&str,default:u32,lo:u64,hi:u64|->Result<u32>{
                match obj.get(key){None=>Ok(default),Some(v)=>v.as_u64().filter(|n|(*n>=lo)&&(*n<=hi)).map(|n|n as u32).ok_or_else(||format!("invalid {key}"))}
            };
            crate::coverage::investigate_failure_auto(store,text(a,"map_id")?,text(a,"run_id")?,
                bounded("max_seeds",3,1,5)?,bounded("depth",4,1,8)?,bounded("limit",30,1,50)?,bounded("max_bytes",48000,4096,262144)?)
        }
        "atto_index_differential_slice" => {
            let obj=a.as_object().ok_or("arguments must be object")?;
            if obj.keys().any(|k|!["map_id","left_run","right_run","semantic_id","depth","limit"].contains(&k.as_str())){
                return Err("unknown differential slice argument".into());
            }
            let depth=match obj.get("depth"){None=>4,Some(v)=>v.as_u64().filter(|n|(1..=8).contains(n)).ok_or("invalid slice depth")? as u32};
            let limit=match obj.get("limit"){None=>30,Some(v)=>v.as_u64().filter(|n|(1..=50).contains(n)).ok_or("invalid slice limit")? as u32};
            crate::coverage::differential_slice(store,text(a,"map_id")?,text(a,"left_run")?,text(a,"right_run")?,text(a,"semantic_id")?,depth,limit)
        }
        "atto_index_coverage_slice" | "atto_index_investigate_failure" => {
            let obj=a.as_object().ok_or("arguments must be object")?;
            if obj.keys().any(|k|!["map_id","run_id","semantic_id","depth","limit"].contains(&k.as_str())) {
                return Err("unknown coverage slice argument".into());
            }
            let depth=match obj.get("depth"){None=>4,Some(v)=>v.as_u64().filter(|n|(1..=8).contains(n)).ok_or("invalid slice depth")? as u32};
            let limit=match obj.get("limit"){None=>30,Some(v)=>v.as_u64().filter(|n|(1..=50).contains(n)).ok_or("invalid slice limit")? as u32};
            crate::coverage::coverage_slice(store,text(a,"map_id")?,text(a,"run_id")?,text(a,"semantic_id")?,
                depth,limit,name=="atto_index_investigate_failure")
        }
        "atto_index_contract_inventory" => crate::coverage::contract_inventory(store,a),
        "atto_index_contract_evidence" => {
            let obj=a.as_object().ok_or("arguments must be object")?;
            if obj.len()!=4||obj.keys().any(|k|!["map_id","semantic_id","test_id","contract_id"].contains(&k.as_str())){
                return Err("invalid contract evidence arguments".into());
            }
            crate::coverage::contract_evidence(store,text(a,"map_id")?,text(a,"semantic_id")?,text(a,"test_id")?,text(a,"contract_id")?)
        }
        "atto_index_compare_runs" => {
            let obj=a.as_object().ok_or("arguments must be object")?;
            if obj.keys().any(|k| !["map_id","left_run","right_run","after","limit"].contains(&k.as_str())) {
                return Err("unknown run comparison argument".into());
            }
            let after=match obj.get("after"){None=>-1,Some(v)=>v.as_i64().ok_or("invalid ordinal cursor")?};
            let limit=match obj.get("limit"){None=>30,Some(v)=>v.as_u64().filter(|n|(1..=100).contains(n)).ok_or("invalid limit")? as u32};
            crate::coverage::compare_runs(store,text(a,"map_id")?,text(a,"left_run")?,text(a,"right_run")?,after,limit)
        }
        "atto_index_fault_localization" | "atto_index_site_test_evidence" => {
            let site=name=="atto_index_site_test_evidence";
            let obj=a.as_object().ok_or("arguments must be object")?;
            let allowed=if site { &["map_id","semantic_id","after","limit"][..] } else { &["map_id","limit"][..] };
            if obj.keys().any(|k| !allowed.contains(&k.as_str())) { return Err("unknown diagnostic argument".into()); }
            let limit=match obj.get("limit") {
                None=>30,
                Some(v)=>v.as_u64().filter(|n|(1..=100).contains(n)).ok_or("invalid diagnostic limit")? as u32,
            };
            if site {
                let after=match obj.get("after"){None=>"",Some(v)=>v.as_str().ok_or("invalid run cursor")?};
                crate::coverage::site_test_evidence(store,text(a,"map_id")?,text(a,"semantic_id")?,after,limit)
            } else { crate::coverage::fault_localization(store,text(a,"map_id")?,limit) }
        }
        "atto_index_coverage_manifest" => crate::coverage::manifest_report(store),
        "atto_index_coverage_maps" => {
            let (after, limit) = coverage_args(a, false)?;
            crate::coverage::maps(store, after.as_str().unwrap_or(""), limit)
        }
        "atto_index_coverage_links" => {
            let (after, limit) = coverage_args(a, true)?;
            crate::coverage::links(store, text(a, "map_id")?, after.as_i64().unwrap_or(-1), limit)
        }
        "atto_index_coverage_gaps" => {
            let (after, limit) = coverage_args(a, true)?;
            crate::coverage::gaps(
                store,
                text(a, "map_id")?,
                after.as_i64().unwrap_or(-1),
                limit,
            )
        }
        "atto_index_status" => {
            let mut v = ix.status()?;
            if let Some(r) = root {
                v["freshness"] = crate::update::staleness(store, r)?;
            }
            Ok(v)
        }
        "atto_index_query" => Err("arbitrary SQL is disabled in MCP; use typed index tools".into()),
        _ => Err(format!("unknown tool '{name}'")),
    }
}

fn coverage_args(a: &Value, gaps: bool) -> Result<(Value, u32)> {
    let obj = a.as_object().ok_or("arguments must be object")?;
    let allowed = if gaps {
        &["map_id", "after", "limit"][..]
    } else {
        &["after", "limit"][..]
    };
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err("unknown coverage argument".into());
    }
    let limit = match obj.get("limit") {
        None => 30,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=100).contains(n))
            .ok_or("invalid coverage limit")? as u32,
    };
    let after = obj
        .get("after")
        .cloned()
        .unwrap_or(if gaps { json!(-1) } else { json!("") });
    if (gaps && !after.is_i64()) || (!gaps && !after.is_string()) {
        return Err("invalid coverage cursor".into());
    }
    Ok((after, limit))
}
fn reply(
    out: &mut impl Write,
    id: &Value,
    result: std::result::Result<Value, (i64, String)>,
) -> std::io::Result<()> {
    let msg = match result {
        Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
        Err((code, m)) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":m}}),
    };
    writeln!(out, "{msg}")?;
    out.flush()
}

pub fn serve(opts: ServeOptions) -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut input = stdin.lock();
    loop {
        let mut line = Vec::new();
        loop {
            let buf = input.fill_buf().map_err(crate::err)?;
            if buf.is_empty() {
                if line.is_empty() {
                    return Ok(());
                }
                return Err("unterminated MCP message".into());
            }
            let end = buf.iter().position(|b| *b == b'\n');
            let n = end.map_or(buf.len(), |i| i + 1);
            if line.len() + n > 65536 {
                return Err("MCP message exceeds 64 KiB".into());
            }
            line.extend_from_slice(&buf[..n]);
            input.consume(n);
            if end.is_some() {
                break;
            }
        }
        let line = std::str::from_utf8(&line).map_err(crate::err)?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                reply(
                    &mut stdout,
                    &Value::Null,
                    Err((-32700, format!("parse error: {e}"))),
                )
                .map_err(crate::err)?;
                continue;
            }
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        if req.get("jsonrpc").and_then(Value::as_str)!=Some("2.0") || method.is_empty() {
            reply(&mut stdout,&id.unwrap_or(Value::Null),Err((-32600,"invalid request".into()))).map_err(crate::err)?;continue;
        }
        let Some(id) = id else { continue };
        if !id.is_string() && !id.is_number() {reply(&mut stdout,&Value::Null,Err((-32600,"invalid request ID".into()))).map_err(crate::err)?;continue;}
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": match req.pointer("/params/protocolVersion").and_then(Value::as_str) {Some("2025-03-26")=>"2025-03-26",_=>"2025-06-18"},
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "atto-index", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Compiler-derived semantic index of an AttoLang workspace. Prefer these tools over grep for: who calls X, how can execution reach file:LINE, which variables are related to V (across functions/actors), what conditions guard a line, what a change impacts. Answers carry coverage gaps and certainty; absence of an edge in a 'partial' function is not evidence of absence."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let mut t = tools();
                if opts.allow_pr && opts.root.is_some() {
                    if let Some(a) = t.as_array_mut() {
                        a.push(pr_tool());
                    }
                }
                Ok(json!({"tools": t}))
            }
            "tools/call" => {
                let name = req
                    .pointer("/params/name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args = req
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or(json!({}));
                let r = (|| -> Result<Value> {
                    if name == "atto_index_pr" {
                        return pr_call(&opts, &args);
                    }
                    if opts.auto_refresh {
                        if let Some(root) = &opts.root {
                            let mut w = Store::open(&opts.db)?;
                            crate::update::update(
                                &mut w,
                                &crate::update::UpdateOptions {
                                    root: root.clone(),
                                    attoc: opts.attoc.clone(),
                                    jobs: 4,
                                    force: false,
                                    compiler_git_sha: None,
                                },
                            )?;
                        }
                    }
                    let store = Store::open_readonly(&opts.db)?;
                    for (alias, path) in &opts.attach {
                        store.attach_readonly(alias, path)?;
                    }
                    call_tool(&store, opts.root.as_deref(), &name, &args)
                })();
                Ok(match r {
                    Ok(v) if v.to_string().len() <= 262144 => {
                        json!({"content":[{"type":"text","text": v.to_string()}], "structuredContent": v, "isError": false})
                    }
                    Ok(_) => {
                        json!({"content":[{"type":"text","text":"response exceeds 256 KiB; reduce query budget"}],"isError":true})
                    }
                    Err(e) => json!({"content":[{"type":"text","text": e}], "isError": true}),
                })
            }
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        reply(&mut stdout, &id, result).map_err(crate::err)?;
    }
}

fn pr_tool() -> Value {
    json!({"name":"atto_index_pr",
        "description":"Fresh, PR-scoped semantic report for merging or reviewing: compiles the merge base, base tip and head tip straight from git objects (cached by blob), then reports functions added/removed/modified on each side (with signature, call, guard and lineage changes), transitive callers of what the PR changed, textual conflicts (git merge-tree) with the functions involved, semantic conflicts git cannot see (both sides changed a function; one side calls what the other removed/re-signatured or changed), and changed-code coverage from exact-build atto-coverage evidence. Use before resolving conflicts or approving a merge.",
        "inputSchema": s(&[("base","string","base ref, e.g. main or origin/main"),("head","string","head ref, e.g. refs/atto-index/pr/42 or a branch"),("depth","integer","caller depth for impact (default 3)")], &["base","head"])})
}

fn pr_call(opts: &ServeOptions, a: &Value) -> Result<Value> {
    let root = opts
        .root
        .as_ref()
        .ok_or("atto_index_pr needs serve --root")?;
    if !opts.allow_pr {
        return Err("atto_index_pr is disabled (start the server with --allow-pr)".into());
    }
    crate::pr::analyze(&crate::pr::PrOptions {
        repo: root.clone(),
        base: text(a, "base")?.to_string(),
        head: text(a, "head")?.to_string(),
        attoc: opts.attoc.clone(),
        cache: root.join(".atto").join("index").join("pr-cache"),
        runtime: opts
            .attach
            .iter()
            .find(|(n, _)| n == "runtime")
            .map(|(_, p)| p.clone()),
        impact_depth: num(a, "depth", 3),
    })
}
