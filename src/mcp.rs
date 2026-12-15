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
        {"name":"atto_index_agent_scalar_call_footprint","description":"Correlate declared resolved scalar calls and recompute syntactic hazard closure; no proof or edit authority","inputSchema":{"type":"object","properties":{"source":{"type":"string"},"expected":{"type":"object"},"receipt":{"type":"object"}},"required":["source","expected","receipt"],"additionalProperties":false}},
        {"name":"atto_index_agent_scalar_runtime","description":"Correlate declared scalar guest execution witnesses and separately pinned outcome expectations; no runtime execution or authority","inputSchema":{"type":"object","properties":{"comparison_request":{"type":"object"},"expected":{"type":"object"},"observation":{"type":"object"}},"required":["comparison_request","expected","observation"],"additionalProperties":false}},
        {"name":"atto_index_agent_scalar_rewrite","description":"Correlate declared accepted scalar rewrite comparison with pinned source and receipt identities; no equivalence or apply authority","inputSchema":{"type":"object","properties":{"before_source":{"type":"string"},"after_source":{"type":"string"},"expected":{"type":"object"},"receipt":{"type":"object"}},"required":["before_source","after_source","expected","receipt"],"additionalProperties":false}},
        {"name":"atto_index_agent_edit_observation","description":"Correlate externally obtained execution observation and independently expected digests; never executes a compiler or authenticates a receipt","inputSchema":{"type":"object","properties":{"recheck_request":{"type":"object"},"expected":{"type":"object"},"observation":{"type":"object"}},"required":["recheck_request","expected","observation"],"additionalProperties":false}},
        {"name":"atto_index_agent_edit_recheck","description":"Correlate a declared two-compile receipt against a recomputed byte-bound repair; not authenticated execution or apply authority","inputSchema":{"type":"object","properties":{"preview_request":{"type":"object"},"expected_plan_sha256":{"type":"string","minLength":64,"maxLength":64},"receipt":{"type":"object"}},"required":["preview_request","expected_plan_sha256","receipt"],"additionalProperties":false}},
        {"name":"atto_index_agent_edit_preview","description":"Preview caller-proposed byte-bound repair in memory; never writes source or certifies semantics","inputSchema":{"type":"object","properties":{"diagnostic":{"type":"object"},"edits":{"type":"array","minItems":1,"maxItems":64}},"required":["diagnostic","edits"],"additionalProperties":false}},
        {"name":"atto_index_agent_return_clauses","description":"Inspect bounded source-bound declared return-clause facts; no compiler execution, authentication, coverage, or edit authority","inputSchema":{"type":"object","properties":{"expected":{"type":"object"},"source":{"type":"string","maxLength":65536},"report":{"type":"object"}},"required":["expected","source","report"],"additionalProperties":false}},
        {"name":"atto_index_agent_diagnostics","description":"Check original source bytes and declared compiler diagnostics, including rejection; no rule attribution, fixes or compliance certification","inputSchema":{"type":"object","properties":{"expected":{"type":"object"},"source":{"type":"string"},"report":{"type":"object"}},"required":["expected","source","report"],"additionalProperties":false}},
        {"name":"atto_index_agent_evidence","description":"Correlate pinned agent rule receipts and coverage assertions against an existing declared static snapshot; never certifies compliance","inputSchema":{"type":"object","properties":{"entries":{"type":"array"},"expected":{"type":"object"},"rule_receipts":{"type":"array"},"test_evidence":{"type":["object","null"]}},"required":["entries","expected","rule_receipts","test_evidence"],"additionalProperties":false}},
        {"name":"atto_index_agent_profile","description":"Read-only strict Atto Agent Profile v1 catalog; no compliance or test claim","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"atto_index_agent_validate","description":"Validate extracted [agent] entries as a duplicate-preserving array of [key, boolean] pairs; no workspace qualification","inputSchema":{"type":"object","properties":{"entries":{"type":"array","minItems":10,"maxItems":10,"items":{"type":"array","minItems":2,"maxItems":2,"prefixItems":[{"type":"string"},{"type":"boolean"}],"items":false}}},"required":["entries"],"additionalProperties":false}},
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
    if let Some(result) = crate::agent_profile::discovery_tool(name, a) {
        return result;
    }
    if name == "atto_index_agent_evidence" {
        return crate::agent_evidence::assess(store, a);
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
    if matches!(name,"atto_index_coverage_manifest"|"atto_index_coverage_maps"|"atto_index_coverage_gaps"|"atto_index_coverage_links") {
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
        let req: Value = match crate::strict_json::parse(line) {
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
                    if let Some(result) = crate::agent_profile::discovery_tool(&name, &args) {
                        return result;
                    }
                    if name == "atto_index_pr" {
                        return pr_call(&opts, &args);
                    }
                    if !tools().as_array().is_some_and(|list| {
                        list.iter().any(|tool| tool["name"].as_str() == Some(name.as_str()))
                    }) {
                        return Err("unknown MCP tool".into());
                    }
                    if !args.is_object() {
                        return Err("MCP arguments must be an object".into());
                    }
                    // Evidence is pinned to an existing snapshot; never refresh it implicitly.
                    if opts.auto_refresh && name != "atto_index_agent_evidence" {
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
