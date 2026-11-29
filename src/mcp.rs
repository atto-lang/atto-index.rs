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
        {"name":"atto_index_paths","description":"Reverse execution paths from entry points (main, functions with no callers, or `from`) to a location/function: call sequence, every branch condition required along the way (including negated earlier arms), and feasibility (structural | contradictory). Use this when a line was hit unexpectedly or an error came from somewhere.",
         "inputSchema": s(&[("to","string","file.atto:LINE or function"),("from","string","optional entry function"),("avoid","array","function qnames the path must not pass through"),("max_paths","integer","default 10"),("max_depth","integer","default 30")], &["to"])},
        {"name":"atto_index_conditions","description":"Intraprocedural branch conditions that must hold to reach a line.",
         "inputSchema": s(&[("at","string","file.atto:LINE")], &["at"])},
        {"name":"atto_index_related","description":"Value lineage independent of names: origins (up), descendants (down) or both, across function and actor boundaries (copy/move/borrow/derive/argument/return/send). Each result says SAME_VALUE, RETURNED_VALUE or DERIVED and gives the edge path.",
         "inputSchema": s(&[("target","string",T),("direction","string","up | down | both (default both)"),("max_depth","integer","default 12"),("limit","integer","default 100")], &["target"])},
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
        {"name":"atto_index_status","description":"Index freshness (stale/unindexed files when a root is known), rejected units, counts, compilers.",
         "inputSchema": s(&[], &[])},
        {"name":"atto_index_query","description":"Read-only SQL over the index (tables: units, functions, bindings, refs, field_refs, calls, flows, guards, sites; attached runtime DBs as runtime.*). WITH RECURSIVE works for custom reachability rules.",
         "inputSchema": s(&[("sql","string","SELECT or WITH query"),("limit","integer","default 200")], &["sql"])}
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
        "atto_index_status" => {
            let mut v = ix.status()?;
            if let Some(r) = root {
                v["freshness"] = crate::update::staleness(store, r)?;
            }
            Ok(v)
        }
        "atto_index_query" => ix.sql(text(a, "sql")?, num(a, "limit", 200)),
        _ => Err(format!("unknown tool '{name}'")),
    }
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
    for line in stdin.lock().lines() {
        let line = line.map_err(crate::err)?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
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
        let Some(id) = id else { continue }; // notification
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": req.pointer("/params/protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "atto-index", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Compiler-derived semantic index of an AttoLang workspace. Prefer these tools over grep for: who calls X, how can execution reach file:LINE, which variables are related to V (across functions/actors), what conditions guard a line, what a change impacts. Answers carry coverage gaps and certainty; absence of an edge in a 'partial' function is not evidence of absence."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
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
                        store
                            .conn
                            .execute(
                                &format!("ATTACH DATABASE ?1 AS {alias}"),
                                [path.to_string_lossy()],
                            )
                            .map_err(crate::err)?;
                    }
                    call_tool(&store, opts.root.as_deref(), &name, &args)
                })();
                Ok(match r {
                    Ok(v) => {
                        json!({"content":[{"type":"text","text": v.to_string()}], "structuredContent": v, "isError": false})
                    }
                    Err(e) => json!({"content":[{"type":"text","text": e}], "isError": true}),
                })
            }
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        reply(&mut stdout, &id, result).map_err(crate::err)?;
    }
    Ok(())
}
