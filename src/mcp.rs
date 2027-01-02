//! Read-only MCP server over stdio (JSON-RPC 2.0, newline-delimited).
//!
//! `atto-index serve --mcp --db PATH [--root DIR] [--auto-refresh --attoc P]`
//!
//! Tools never modify source code. With `--auto-refresh`, ordinary queries
//! run an incremental update. Agent evidence and incident queries keep the
//! caller's existing snapshot. `atto_index_status` reports staleness.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::agents::{AgentLog, Recorder};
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
    /// What to record about this session for the local console.
    pub agent_log: AgentLog,
}

fn s(props: &[(&str, &str, &str)], required: &[&str]) -> Value {
    let mut p = serde_json::Map::new();
    for (name, ty, desc) in props {
        let mut field = json!({"type": ty, "description": desc});
        match *name {
            "depth" | "max_depth" => {
                field["minimum"] = json!(1);
                field["maximum"] = json!(64);
            }
            "limit" | "max_paths" => {
                field["minimum"] = json!(1);
                field["maximum"] = json!(1000);
            }
            "max_tokens" => {
                field["minimum"] = json!(1);
                field["maximum"] = json!(32000);
            }
            "avoid" => {
                field["maxItems"] = json!(64);
                field["items"] = json!({"type":"string"});
            }
            _ => {}
        }
        if *name == "limit" && *desc == "1..100" {
            field["maximum"] = json!(100);
        }
        p.insert((*name).into(), field);
    }
    json!({"type": "object", "properties": p, "required": required, "additionalProperties": false})
}

pub fn tools() -> Value {
    const T: &str = "Target: a function qname (`process`), `fn#binding` (`process#payable`), a binding name, `Owner.field`, a `file.atto:LINE` location, or a qualified key from an earlier answer.";
    json!([
        crate::error_query::tool(),
        crate::diagnostics::tool(),
        {"name":"atto_index_diagnostic_editor","description":"Project source-bound compiler reports to UTF-16 ranges and advisory edit previews","inputSchema":{"type":"object","properties":{"expected":{"type":"object"},"source":{"type":"string"},"report":{"type":"object"}},"required":["expected","source","report"],"additionalProperties":false}},
        {"name":"atto_index_diagnostic_explain","description":"Look up a compiler diagnostic in the pinned catalog. Supply the compiler owner to resolve legacy spellings.","inputSchema":s(&[("code","string","diagnostic code"),("owner","string","catalog owner such as rs or llvm")],&["code"])},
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
        {"name":"atto_index_fault_localization","description":"Rank exact-map runtime sites by Ochiai statistical association with failing tests; includes failed diagnostic receipts, never causation or release qualification.","inputSchema":s(&[("map_id","string","exact map ID"),("limit","integer","1..100")],&["map_id"])},
        {"name":"atto_index_site_test_evidence","description":"Per-run hits, outcomes and eligible assertion evidence for an exact semantic site; null count is not proof of non-execution.","inputSchema":s(&[("map_id","string","exact map ID"),("semantic_id","string","exact semantic site ID"),("after","string","run ID cursor"),("limit","integer","1..100")],&["map_id","semantic_id"])},
        {"name":"atto_index_differential_slice","description":"Compare two complete same-map run receipts on a shared backward static slice; preserve unknown and unobserved sites. No causal or temporal inference.","inputSchema":s(&[("map_id","string","exact map ID"),("left_run","string","left run ID"),("right_run","string","right run ID"),("semantic_id","string","exact seed site ID"),("depth","integer","1..8"),("limit","integer","1..50")],&["map_id","left_run","right_run","semantic_id"])},
        {"name":"atto_index_coverage_slice","description":"Backward static slice from exact region/error site; annotate co-located compiler keys with exact-run coverage, retaining unknown dependencies.","inputSchema":s(&[("map_id","string","exact map ID"),("run_id","string","exact complete run ID"),("semantic_id","string","exact seed site ID"),("depth","integer","1..8"),("limit","integer","1..50")],&["map_id","run_id","semantic_id"])},
        {"name":"atto_index_investigate_failure_auto","description":"Automatically rank observed mapped seeds for an exact failed run and return bounded deduplicated static investigation context; diagnostic association only.","inputSchema":s(&[("map_id","string","exact map ID"),("run_id","string","failed run ID"),("max_seeds","integer","1..5"),("depth","integer","1..8"),("limit","integer","1..50"),("max_bytes","integer","4096..262144 serialized JSON bytes")],&["map_id","run_id"])},
        {"name":"atto_index_incident","description":"Explain one observed failure with exact site, source and fact identity, static callers and test hits from the same map. Requires attached runtime coverage.","inputSchema":s(&[("map_id","string","coverage map"),("run_id","string","failed run"),("semantic_id","string","observed site")],&["map_id","run_id","semantic_id"])},
        {"name":"atto_index_investigate_failure","description":"Seeded failure investigation: failed exact run, observed region/error site, static backward slice, runtime annotations and raw seed assertions; not a causal trace.","inputSchema":s(&[("map_id","string","exact map ID"),("run_id","string","failed run ID"),("semantic_id","string","observed seed site ID"),("depth","integer","1..8"),("limit","integer","1..50")],&["map_id","run_id","semantic_id"])},
        {"name":"atto_index_contract_inventory","description":"Review pinned test/site/contract obligations; optionally require scoped content-bound receipts. Diagnostic only.","inputSchema":{"type":"object","additionalProperties":false,"required":["map_id","snapshot_id","static_manifest_sha256","obligations"],"properties":{"map_id":{"type":"string","pattern":"^[0-9a-f]{64}$"},"snapshot_id":{"type":"string","pattern":"^[0-9a-f]{64}$"},"static_manifest_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"obligations":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["semantic_id","test_id","contract_id"],"properties":{"semantic_id":{"type":"string","minLength":1,"maxLength":512},"test_id":{"type":"string","minLength":1,"maxLength":512},"contract_id":{"type":"string","minLength":1,"maxLength":512}}}},"content_binding":{"type":"object","additionalProperties":false,"required":["source_tree","artifact_sha256","inventory_sha256","tests"],"properties":{"source_tree":{"type":"string","pattern":"^([0-9a-f]{40}|[0-9a-f]{64})$"},"artifact_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"inventory_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"tests":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["test_id","test_sha256"],"properties":{"test_id":{"type":"string","pattern":"^[A-Za-z0-9_.:/-]{1,512}$"},"test_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}}}}}}}}},
        {"name":"atto_index_contract_evidence","description":"Check a specific declared test/site/contract receipt; distinguishes missing, duplicate, invalid, not observed and observed without the named assertion. Not a proof.","inputSchema":s(&[("map_id","string","exact map ID"),("semantic_id","string","exact site ID"),("test_id","string","expected test ID"),("contract_id","string","expected contract ID")],&["map_id","semantic_id","test_id","contract_id"])},
        {"name":"atto_index_compare_runs","description":"Compare exact same-map complete loss-free unsaturated run receipts; returns differing site counters, not temporal divergence or causal paths.","inputSchema":s(&[("map_id","string","exact map ID"),("left_run","string","left run ID"),("right_run","string","right run ID"),("after","integer","ordinal cursor"),("limit","integer","1..100")],&["map_id","left_run","right_run"])},
        {"name":"atto_query","description":"Read-only AQL preview","inputSchema":s(&[("query","string","AQL query")],&["query"])},
        {"name":"atto_index_escape_explain","description":"Explain a current snapshot-bound escape boundary for a stable allocation ID. Returns a retention path, partial-coverage UNKNOWN or no known path; never authorizes placement.",
         "inputSchema":s(&[("owner","string","qualified indexed function key"),("allocation_id","string","64 lowercase hex stable allocation ID"),("boundary","string","return | longer_lived_store | suspension | actor_task | foreign | unknown | deferred")],&["owner","allocation_id","boundary"])},
        {"name":"atto_index_search","description":"Search every indexed file, including files the compiler rejected. Modes: text, regex (both narrowed by a trigram index, with the enclosing declaration), symbol (words or a name, ranked), signature (a shape such as `(int, _) -> bool`).",
         "inputSchema": s(&[("query","string","what to find"),("mode","string","text | regex | symbol | signature (default text)"),("path","string","only paths containing this"),("limit","integer","default 50")], &["query"])},
        {"name":"atto_index_outline","description":"Declarations in a file with line ranges and signatures, or the contents of a directory.",
         "inputSchema": s(&[("path","string","file or directory; omit for the root"),("limit","integer","default 200")], &[])},
        {"name":"atto_index_map","description":"The most depended-on declarations in the codebase, or around a focus, inside a token budget.",
         "inputSchema": s(&[("focus","string","optional symbol, file or directory"),("max_tokens","integer","default 2000")], &[])},
        {"name":"atto_index_relations","description":"Two-way relations: calls, types, implements, imports, mutates, effects, messages, supervises, tests, diagnostics, deadlocks. Omit relation to list them.",
         "inputSchema": s(&[("relation","string","relation name"),("target","string","symbol, file, message type or code"),("direction","string","forward | reverse (default reverse)"),("limit","integer","default 100")], &[])},
        {"name":"atto_index_locate","description":"Paste a stack trace, compiler output, borrow checker findings (text or JSON) or test log: maps each frame to code, checks that neighbouring frames call each other and lists tests to run.",
         "inputSchema": s(&[("text","string","pasted output"),("limit","integer","max frames (default 50)")], &["text"])},
        {"name":"atto_index_brief","description":"Where to start on a task described in words: ranked declarations, related code, existing implementations, tests, and task words the code never mentions.",
         "inputSchema": s(&[("task","string","the feature or bug in words"),("max_tokens","integer","default 6000")], &["task"])},
        {"name":"atto_index_what_if","description":"What must or may change if a declaration is changed: remove, rename, signature, suspend, variant.",
         "inputSchema": s(&[("target","string","symbol or file.atto:LINE"),("change","string","remove | rename | signature | suspend | variant"),("limit","integer","default 100")], &["target","change"])},
        {"name":"atto_index_about","description":"Everything known about one declaration: definition, who uses it, what it calls, tests, effects, members, implementations, imports, whether main or an actor reaches it, logs and config when indexed, and (with serve --root --allow-pr) when it first reached the main branch and what last changed it.",
         "inputSchema": s(&[("target","string","symbol or file.atto:LINE"),("limit","integer","per list, default 20")], &["target"])},
        {"name":"atto_index_questions","description":"The 40 questions SREs and coding agents most often ask about a codebase, ranked, with what this index can answer. Start here for logging, tracing, error handling, configuration, dependency and reliability questions.",
         "inputSchema": s(&[("audience","string","sre or llm; omit for all")], &[])},
        {"name":"atto_index_answer","description":"Answer one catalog question by id (for example swallowed-errors, missing-timeouts, sensitive-logs, which-log) with file and line evidence, basis, limits and coverage.",
         "inputSchema": s(&[("question","string","Question id or rank from atto_index_questions"),("target","string","File, directory or function; the log message for which-log"),("limit","integer","Max rows (default 50)")], &["question"])},
        {"name":"atto_index_match_log","description":"Find the source statement that produced a runtime log or error message, ranked, with the conditions under which it runs.",
         "inputSchema": s(&[("message","string","The message as seen at runtime"),("limit","integer","Max matches (default 10)")], &["message"])},
        {"name":"atto_index_runs","description":"Programs recorded on this machine with `atto-index run -- COMMAND`. Without `run`, lists them newest first. With `run`, shows how it ended, its first error, errors and log messages tied to source lines, and where time went. Values printed at runtime are not stored.",
         "inputSchema": s(&[("run","string","Run ID, latest, last-good or last-failed; omit to list runs"),("limit","integer","Max rows (default 20 runs, 50 messages)")], &[])},
        {"name":"atto_index_run_diff","description":"What differs between two recorded runs: errors and messages that are new or gone, changed counts, settings and source files. Use it to compare a failed run with a good one, or to check that a fix worked without adding another error.",
         "inputSchema": s(&[("before","string","Run ID or last-failed; default is the last good run of the same command"),("after","string","Run ID (default latest)"),("limit","integer","Max rows per list (default 50)")], &[])},
        {"name":"atto_index_run_function","description":"Did this function show up in the logs of a recorded run? Answers seen, not_seen (which does not prove it never ran) or cant_tell, with the reason.",
         "inputSchema": s(&[("target","string","Function name or Owner.method"),("run","string","Run ID, latest, last-good or last-failed (default latest)")], &["target"])},
        {"name":"atto_index_races","description":"Race conditions that `atto test --race` or `--fuzz` made happen in compiled Atto programs: deadlocks, lost updates, stale decisions, messages lost at shutdown or to a full mailbox, results that depend on message order. Each has the source lines, the steps, both results, a schedule that repeats it, and whether it is open, fixed or from older source. Also lists which programs were tested and how completely.",
         "inputSchema": s(&[("target","string","Actor, Actor.field, file.atto, file.atto:LINE or a class such as lost-update; omit for all"),("limit","integer","Max races (default 20)")], &[])},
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

/// Dispatch one synchronous request with a shared queue and execution deadline.
/// A host may cancel from another thread using a clone of the control.
pub fn call_tool_controlled(
    store: &Store,
    root: Option<&std::path::Path>,
    name: &str,
    a: &Value,
    control: &crate::QueryControl,
) -> Result<Value> {
    crate::query_budget::controlled(&store.conn, control, || call_tool(store, root, name, a))
}

pub fn call_tool(
    store: &Store,
    root: Option<&std::path::Path>,
    name: &str,
    a: &Value,
) -> Result<Value> {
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

    // Adapters recurse into one typed leaf. Discovery does no SQLite work.
    if let Some(result) = crate::agent_profile::discovery_tool(name, a) {
        return result;
    }
    let _permit = crate::scan_admission::admit()?;
    crate::query_budget::check()?;
    // Error flow owns its read transaction and must not nest it.
    if name == crate::error_query::TOOL {
        return crate::error_query::query(store, a);
    }
    if name == "atto_index_agent_evidence" {
        return crate::agent_evidence::assess(store, a);
    }
    // All public typed dispatch lanes share one leaf budget owner. AQL
    // adapters above resolve to a typed leaf before entering either scope.
    crate::query::with_materialization_budget(|| {
        store.with_query_budget(|| {
            // Error inventory reads own their snapshot, like coverage.
            if name == crate::diagnostics::TOOL {
                return crate::diagnostics::query(store, a);
            }
            if name == crate::error_query::TOOL {
                return crate::error_query::query(store, a);
            }
            // Coverage helpers own their complete multi-database read transaction.
            if matches!(name,"atto_index_incident"|"atto_index_coverage_manifest"|"atto_index_coverage_maps"|"atto_index_coverage_gaps"|"atto_index_coverage_links"|"atto_index_escape_explain"|"atto_index_fault_localization"|"atto_index_site_test_evidence"|"atto_index_compare_runs"|"atto_index_contract_inventory"|"atto_index_contract_evidence"|"atto_index_coverage_slice"|"atto_index_investigate_failure"|"atto_index_investigate_failure_auto"|"atto_index_differential_slice") {
                return call_tool_snapshot(store,root,name,a);
            }
            store.read_snapshot(|store| call_tool_snapshot(store,root,name,a))
        })
    })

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
        "atto_index_search" => crate::code_map::search(&ix, &crate::code_map::Search {
            query: text(a, "query")?,
            mode: a.get("mode").and_then(Value::as_str).unwrap_or("text"),
            path: a.get("path").and_then(Value::as_str),
            limit: num(a, "limit", 50),
        }),
        "atto_index_outline" => crate::code_map::outline(&ix, a.get("path").and_then(Value::as_str), num(a, "limit", 200)),
        "atto_index_map" => crate::code_map::map(&ix, a.get("focus").and_then(Value::as_str), num(a, "max_tokens", 2000)),
        "atto_index_relations" => crate::code_map::relations(&ix, a.get("relation").and_then(Value::as_str),
            a.get("target").and_then(Value::as_str), a.get("direction").and_then(Value::as_str) != Some("forward"), num(a, "limit", 100)),
        "atto_index_locate" => crate::code_map::locate(&ix, text(a, "text")?, num(a, "limit", 50)),
        "atto_index_brief" => crate::code_map::brief(&ix, text(a, "task")?, num(a, "max_tokens", 6000)),
        "atto_index_what_if" => crate::code_map::what_if(&ix, text(a, "target")?, text(a, "change")?, num(a, "limit", 100)),
        "atto_index_about" => crate::code_map::about(&ix, text(a, "target")?, num(a, "limit", 20)),
        "atto_index_questions" => crate::questions::catalog(a.get("audience").and_then(Value::as_str)),
        "atto_index_answer" => crate::questions::answer(&ix, text(a, "question")?,
            a.get("target").and_then(Value::as_str), num(a, "limit", 50)),
        "atto_index_match_log" => crate::questions::match_log(&ix, text(a, "message")?, num(a, "limit", 10)),
        "atto_index_runs" | "atto_index_run_diff" | "atto_index_run_function" => {
            let db = store.conn.path().filter(|p| !p.is_empty()).ok_or("runs need an index stored in a file")?;
            crate::runs::query(&crate::runs::path_beside(std::path::Path::new(db)), name, a)
        }
        "atto_index_races" => {
            let db = store.conn.path().filter(|p| !p.is_empty()).ok_or("races need an index stored in a file")?;
            crate::races::query(&crate::races::path_beside(std::path::Path::new(db)), Some(&store.conn), root, a)
        }
        "atto_index_actors" => ix.actors(a.get("name").and_then(Value::as_str)),
        "atto_index_impact" => {
            ix.impact(text(a, "target")?, num(a, "depth", 4), num(a, "limit", 200))
        }
        "atto_index_context" => ix.context(
            text(a, "target")?,
            a.get("task").and_then(Value::as_str).unwrap_or("general"),
            num(a, "max_tokens", 6000),
        ),
        "atto_index_incident" => {
            if a.as_object().map(|o|o.len())!=Some(3) {return Err("expected three incident identifiers".into());}
            crate::coverage::incident(store,text(a,"map_id")?,text(a,"run_id")?,text(a,"semantic_id")?)
        }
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
        "atto_index_escape_explain" => {
            let obj=a.as_object().ok_or("escape arguments must be an object")?;
            if obj.len()!=3 || obj.keys().any(|k|!["owner","allocation_id","boundary"].contains(&k.as_str())) {
                return Err("escape query requires exactly owner, allocation_id and boundary".into());
            }
            let owner=text(a,"owner")?;
            if owner.is_empty() || owner.len()>1024 || owner.chars().any(char::is_control) {
                return Err("invalid escape owner".into());
            }
            let id_text=text(a,"allocation_id")?;
            if id_text.len()!=64 || !id_text.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) {
                return Err("allocation_id must be 64 lowercase hex characters".into());
            }
            let mut id=[0u8;32];
            for (i,byte) in id.iter_mut().enumerate() {
                *byte=u8::from_str_radix(&id_text[2*i..2*i+2],16).map_err(crate::err)?;
            }
            let boundary=match text(a,"boundary")? {
                "return"=>crate::escape_reference::Boundary::Return,
                "longer_lived_store"=>crate::escape_reference::Boundary::LongerLivedStore,
                "suspension"=>crate::escape_reference::Boundary::Suspension,
                "actor_task"=>crate::escape_reference::Boundary::ActorOrTask,
                "foreign"=>crate::escape_reference::Boundary::ForeignOrOpaque,
                "unknown"=>crate::escape_reference::Boundary::Unknown,
                "deferred"=>crate::escape_reference::Boundary::Deferred,
                _=>return Err("unknown escape boundary".into()),
            };
            let explanation=crate::escape_store::explain(store,owner,id,boundary)?;
            Ok(match explanation {
                crate::escape_store::StableExplanation::RetentionPath(path)=>json!({
                    "status":"MAY_ESCAPE","boundary":text(a,"boundary")?,"path":path.iter().map(|id|id.iter().map(|b|format!("{b:02x}")).collect::<String>()).collect::<Vec<_>>(),
                    "evidence":"ASSERTED_GRAPH","placement_authorized":false
                }),
                crate::escape_store::StableExplanation::PartialCoverage=>json!({
                    "status":"UNKNOWN","reason":"partial graph coverage","placement_authorized":false
                }),
                crate::escape_store::StableExplanation::NoKnownPath{partial}=>json!({
                    "status":"NO_KNOWN_PATH","partial":partial,"placement_authorized":false
                }),
            })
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
// Limit the complete JSON-RPC wire frame, including escaped text, duplicate
// structured content, error messages, request ID, envelope and newline.
const MAX_REPLY_BYTES: usize = 256 * 1024;

struct ReplyBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for ReplyBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "MCP response exceeds wire budget",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn encode_bounded(value: &Value, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = ReplyBuffer {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut buf, value).map_err(std::io::Error::other)?;
    Ok(buf.bytes)
}

/// The bytes sent, and whether they carry `result` rather than a budget error.
fn reply(
    out: &mut impl Write,
    id: &Value,
    result: std::result::Result<Value, (i64, String)>,
) -> std::io::Result<(usize, bool)> {
    let msg = match result {
        Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
        Err((code, m)) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":m}}),
    };
    let (bytes, whole) = match encode_bounded(&msg, MAX_REPLY_BYTES - 1) {
        Ok(bytes) => (bytes, true),
        Err(_) => {
            let bounded_error = json!({
                "jsonrpc":"2.0","id":id,
                "error":{"code":-32000,"message":"response exceeds 256 KiB wire budget; reduce query budget"}
            });
            let bytes = match encode_bounded(&bounded_error, MAX_REPLY_BYTES - 1) {
                Ok(bytes) => bytes,
                Err(_) => encode_bounded(
                    &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32000,"message":"response exceeds wire budget"}}),
                    MAX_REPLY_BYTES - 1,
                )?,
            };
            (bytes, false)
        }
    };
    // Never emit a partial JSON frame merely because serialization exceeded
    // the budget. Transport I/O failures still terminate the session.
    out.write_all(&bytes)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok((bytes.len() + 1, whole))
}

fn tool_response(result: Result<Value>) -> Value {
    match result {
        Ok(value) => match encode_bounded(&value, MAX_REPLY_BYTES) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => json!({
                    "content":[{"type":"text","text":text}],
                    "structuredContent":value,"isError":false
                }),
                Err(_) => json!({"content":[{"type":"text","text":"response encoding failed"}],"isError":true}),
            },
            Err(_) => json!({"content":[{"type":"text","text":"response exceeds 256 KiB; reduce query budget"}],"isError":true}),
        },
        Err(error) => json!({"content":[{"type":"text","text":error}],"isError":true}),
    }
}

const HIST_SUSPECTS: &str = "atto_index_hist_suspects";
const HIST_SEAMS: &str = "atto_index_hist_seams";
const HIST_RESOLUTIONS: &str = "atto_index_hist_resolutions";
const HIST_FN: &str = "atto_index_hist_fn";
const ABOUT: &str = "atto_index_about";

fn hist_tools() -> Vec<Value> {
    vec![
        json!({"name": HIST_SUSPECTS,
            "description": "Which commits could have introduced a defect near file:LINE? Reads the history store (.atto/index/history.sqlite): seams (edges of each first-parent hunk, including deletion points blame cannot see) carried forward to the indexed HEAD, git blame of the lines around it, how recently each commit changed the file and, once `atto-index hist facts` has run, commits that changed the enclosing function (same_entity) or something it depends on (upstream). Every reason has a basis and certainty, and `ranks` gives its place in each list. Candidates narrow a bisect; they are not verdicts. Read `channels` and `gaps`: a file the compiler rejected has no function history.",
            "inputSchema": s(&[("loc","string","file:LINE at the indexed HEAD"),("radius","integer","seam distance in lines (default 5)"),("since","string","only commits after this ref"),("limit","integer","max suspects (default 20)")], &["loc"])}),
        json!({"name": HIST_SEAMS,
            "description": "Seams currently anchored in a file or line range (PATH or PATH:A-B), with the commit and hunk that made each.",
            "inputSchema": s(&[("range","string","PATH or PATH:A-B"),("limit","integer","max seams (default 200)")], &["range"])}),
        json!({"name": HIST_FN,
            "description": "Every recorded commit that changed a function, newest first, and how: signature, guard, call_edge, effect, flow, literal_only, body or formatting. Follows file renames and arity changes. Needs `atto-index hist facts`; commits without facts are listed under gaps.",
            "inputSchema": s(&[("fn","string","UNIT::NAME/ARITY, an unambiguous NAME, or PATH:LINE"),("limit","integer","max changes (default 50)")], &["fn"])}),
        json!({"name": HIST_RESOLUTIONS,
            "description": "How merge, rebase and cherry-pick conflicts were resolved: ours, theirs, both, base, dropped, rewritten, or markers_committed, plus edits a clean merge does not explain (outside_conflict). Merges are reconstructed with git merge-tree, so outcomes are certainty MAY; rebases appear only if captured with `atto-index hist record-resolution`.",
            "inputSchema": s(&[("merge","string","only this commit"),("path","string","only this file"),("outcome","string","only this outcome"),("limit","integer","max regions (default 50)")], &[])}),
    ]
}

/// Git-reading history tools share the `--allow-pr` trust opt-in.
fn hist_call(opts: &ServeOptions, name: &str, a: &Value) -> Result<Value> {
    let root = opts
        .root
        .as_ref()
        .ok_or("history tools need serve --root")?;
    if !opts.allow_pr {
        return Err("history tools are disabled (start the server with --allow-pr)".into());
    }
    let db = crate::history::default_db(root);
    if opts.auto_refresh {
        crate::history::update(&crate::history::UpdateOptions::new(root))?;
    }
    let optional_text = |k: &str| -> Result<Option<&str>> {
        match a.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.as_str())),
            Some(_) => Err(format!("'{k}' must be a string")),
        }
    };
    if name == HIST_RESOLUTIONS {
        crate::history_merge::resolutions_in_repo(
            root,
            &db,
            &crate::history_merge::ResolutionsQuery {
                merge: optional_text("merge")?,
                path: optional_text("path")?,
                outcome: optional_text("outcome")?,
                limit: num(a, "limit", crate::history_merge::DEFAULT_LIMIT),
            },
        )
    } else if name == HIST_FN {
        crate::history_fn::fn_in_repo(
            root,
            &db,
            text(a, "fn")?,
            num(a, "limit", crate::history_fn::DEFAULT_FN_LIMIT),
        )
    } else if name == HIST_SUSPECTS {
        crate::history::suspects_in_repo(&crate::history::SuspectsRequest {
            repo: root,
            db: &db,
            loc: text(a, "loc")?,
            radius: i64::try_from(num(a, "radius", crate::history::DEFAULT_RADIUS as usize))
                .unwrap_or(i64::MAX),
            limit: num(a, "limit", crate::history::DEFAULT_SUSPECTS_LIMIT),
            since: optional_text("since")?,
        })
    } else {
        crate::history::seams_in_repo(
            root,
            &db,
            text(a, "range")?,
            num(a, "limit", crate::history::DEFAULT_SEAMS_LIMIT),
        )
    }
}


#[cfg(test)]
mod reply_budget_tests {
    use super::*;

    #[test]
    fn encoder_admits_exact_bound_only() {
        for size in 0..=128 {
            let value = json!("x".repeat(size));
            assert_eq!(encode_bounded(&value, size + 2).unwrap().len(), size + 2);
            assert!(encode_bounded(&value, size + 1).is_err());
        }
    }

    #[test]
    fn complete_reply_is_bounded_and_valid_json() {
        for (value, expect_wire_error) in [
            (json!({"source":"x".repeat(MAX_REPLY_BYTES / 3)}), false),
            (json!({"source":"\\\n\"".repeat(MAX_REPLY_BYTES / 8)}), true),
            (json!({"source":"é".repeat(MAX_REPLY_BYTES)}), false),
        ] {
            let mut out = Vec::new();
            let id = json!(42);
            reply(&mut out, &id, Ok(tool_response(Ok(value)))).unwrap();
            assert!(out.len() <= MAX_REPLY_BYTES);
            assert_eq!(out.last(), Some(&b'\n'));
            assert_eq!(out.iter().filter(|&&b| b == b'\n').count(), 1);
            let parsed: Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(parsed["id"], id);
            assert_eq!(parsed.get("error").is_some(), expect_wire_error);
            if !expect_wire_error {
                assert!(parsed["result"]["isError"].is_boolean());
            }
        }
    }

    #[test]
    fn rejected_frame_does_not_poison_next_response() {
        let mut out = Vec::new();
        reply(&mut out, &json!(1), Ok(json!("x".repeat(MAX_REPLY_BYTES)))).unwrap();
        reply(&mut out, &json!(2), Ok(json!({"ok":true}))).unwrap();
        let frames: Vec<Value> = out
            .split(|&b| b == b'\n')
            .filter(|frame| !frame.is_empty())
            .map(|frame| serde_json::from_slice(frame).unwrap())
            .collect();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["id"], 1);
        assert_eq!(frames[0]["error"]["code"], -32000);
        assert_eq!(frames[1]["id"], 2);
        assert_eq!(frames[1]["result"]["ok"], true);
    }

    #[test]
    fn oversized_error_is_replaced_without_truncation() {
        let mut out = Vec::new();
        reply(&mut out, &json!("request"), Err((-32603, "x".repeat(MAX_REPLY_BYTES)))).unwrap();
        assert!(out.len() <= MAX_REPLY_BYTES);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["id"], "request");
        assert_eq!(parsed["error"]["code"], -32000);
    }

    #[test]
    fn normal_tool_response_preserves_structured_and_text_content() {
        let value = json!({"answer":42});
        let response = tool_response(Ok(value.clone()));
        assert_eq!(response["structuredContent"], value);
        assert_eq!(response["isError"], false);
        let text: Value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, value);
    }
}

// One operator capability decision governs both discovery and invocation.
pub(crate) fn available_tools(allow_pr: bool, has_root: bool) -> Value {
    let mut catalog = tools();
    if allow_pr && has_root {
        if let Some(entries) = catalog.as_array_mut() {
            entries.push(pr_tool());
            entries.extend(hist_tools());
        }
    }
    catalog
}

/// Keep the setup page and the running server on the same discovery policy.
pub(crate) fn configured_tools(
    allow_pr: bool,
    has_root: bool,
    attach: &[(String, PathBuf)],
) -> Value {
    let mut catalog = available_tools(allow_pr, has_root);
    if !attach.iter().any(|(alias, _)| alias.eq_ignore_ascii_case("runtime")) {
        catalog.as_array_mut().unwrap().retain(|tool| tool["name"] != "atto_index_incident");
    }
    catalog
}

// Validate the current catalog's flat argument schemas before opening a
// database or performing opt-in refresh. Nested future schemas require
// their own validation; this is not a general JSON Schema implementation.
fn admit_tool(catalog: &Value, name: &str, args: &Value) -> Result<()> {
    if [HIST_SUSPECTS, HIST_SEAMS, HIST_RESOLUTIONS, HIST_FN].contains(&name)
        && !catalog
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| entry["name"].as_str() == Some(name)))
    {
        return Err("history tools are disabled (start the server with --allow-pr)".into());
    }
    let entry = catalog
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["name"].as_str() == Some(name)))
        .ok_or("unknown or disabled MCP tool")?;
    if name == crate::diagnostics::TOOL {
        return crate::diagnostics::admit(args);
    }
    // Error-flow uses operation-specific nested site keys. Admit before
    // any opt-in refresh or database access.
    if name == crate::error_query::TOOL {
        return crate::error_query::admit_args(args);
    }
    let schema = &entry["inputSchema"];
    let properties = schema["properties"].as_object().ok_or("invalid tool schema")?;
    let args = args.as_object().ok_or("MCP arguments must be an object")?;
    if let Some(required) = schema["required"].as_array() {
        for key in required {
            let key = key.as_str().ok_or("invalid tool schema")?;
            if !args.contains_key(key) {
                return Err("missing required MCP argument".into());
            }
        }
    }
    for (key, value) in args {
        let field = properties.get(key).ok_or("unknown MCP argument")?;
        let valid = match field["type"].as_str() {
            Some("string") => value.as_str().is_some_and(|s| {
                field["maxLength"].as_u64().is_none_or(|max| s.len() as u64 <= max)
            }),
            Some("integer") => value.as_i64().is_some_and(|n| {
                let min = field["minimum"].as_i64().unwrap_or(-1);
                let max = field["maximum"].as_i64().unwrap_or(i64::MAX);
                (min..=max).contains(&n)
            }),
            Some("array") => value.as_array().is_some_and(|items| {
                field["maxItems"].as_u64().is_some_and(|max| items.len() as u64 <= max)
                    && field["items"]["type"] == "string"
                    && items.iter().all(Value::is_string)
            }),
            _ => false,
        };
        if !valid {
            return Err("invalid MCP argument type or range".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    #[test]
    fn catalog_and_capability_agree() {
        for allow_pr in [false, true] {
            for has_root in [false, true] {
                let catalog = available_tools(allow_pr, has_root);
                let admitted = admit_tool(&catalog, "atto_index_pr", &json!({"base":"main","head":"feature"})).is_ok();
                assert_eq!(admitted, allow_pr && has_root);
                assert!(admit_tool(&catalog, "atto_index_status", &json!({})).is_ok());
                assert!(admit_tool(&catalog, "unregistered_tool", &json!({})).is_err());
            }
        }
    }

    #[test]
    fn diagnostic_lookup_is_owner_scoped_and_database_free() {
        let name = "atto_index_diagnostic_explain";
        let catalog = available_tools(false, false);
        let run = |args: Value| crate::agent_profile::discovery_tool(name, &args).unwrap();
        for owner in ["rs", "llvm"] {
            let args = json!({"code":"E_UNBOUND","owner":owner});
            admit_tool(&catalog, name, &args).unwrap();
            let result = run(args).unwrap();
            assert_eq!(result["definition"]["owner"], owner);
        }
        assert_eq!(run(json!({"code":"E_UNBOUND"})).unwrap()["status"], "unregistered");
        for args in [json!({}), json!({"code":"E__BAD"}), json!({"code":"E_TYPE","owner":"unknown"}),
                     json!({"code":"E_TYPE","path":"history.db"})] {
            assert!(run(args).is_err());
        }
    }

    #[test]
    fn error_flow_nested_admission_preserves_current_main_tool() {
        let catalog = available_tools(false, false);
        let name = crate::error_query::TOOL;
        let mut request = json!({
            "op":"origins","unit":"a.atto","profile":"STRICT","generation":0,
            "graph_sha256":"0".repeat(64),
            "site":{"snapshot":"0".repeat(64),"module":0,"declaration":0,"node":0}
        });
        assert!(admit_tool(&catalog, name, &request).is_ok());
        request["site"]["node"] = json!(4096);
        assert!(admit_tool(&catalog, name, &request).is_err());
        request["site"]["node"] = json!(0);
        request["limit"] = json!(101);
        assert!(admit_tool(&catalog, name, &request).is_err());
        request["limit"] = json!(1);
        request["extra"] = json!(true);
        assert!(admit_tool(&catalog, name, &request).is_err());
    }

    #[test]
    fn argument_admission_matches_numeric_domain() {
        let catalog = available_tools(false, false);
        for depth in -2..=66 {
            for limit in [0, 1, 1000, 1001] {
                let args = json!({"target":"f","depth":depth,"limit":limit});
                assert_eq!(
                    admit_tool(&catalog, "atto_index_callers", &args).is_ok(),
                    (1..=64).contains(&depth) && (1..=1000).contains(&limit)
                );
            }
        }
    }

    #[test]
    fn rejects_malformed_arguments_without_store_access() {
        let catalog = available_tools(false, false);
        for args in [
            json!(null),
            json!([]),
            json!({}),
            json!({"target":false}),
            json!({"target":"f","limit":1.0}),
            json!({"target":"f","extra":true}),
        ] {
            assert!(admit_tool(&catalog, "atto_index_resolve", &args).is_err());
        }
        assert!(admit_tool(&catalog, "atto_index_paths", &json!({"to":"f","avoid":["g",false]})).is_err());
        assert!(admit_tool(&catalog, "atto_index_paths", &json!({"to":"f","avoid":["g"]})).is_ok());
        for limit in [1, 100, 101, 1000] {
            assert_eq!(
                admit_tool(&catalog, "atto_index_coverage_maps", &json!({"limit":limit})).is_ok(),
                limit <= 100
            );
        }
        assert!(admit_tool(&catalog, "atto_index_coverage_links", &json!({"map_id":"m","after":-1})).is_ok());

    }
}

// MCP initialization is a one-way session handshake. Notifications cannot
// invoke tools; only the initialized notification advances a negotiated session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
    New,
    Negotiated,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionAction {
    Ignore,
    Initialize,
    Dispatch,
    Reject(i64),
}

impl Session {
    fn admit(&mut self, method: &str, has_id: bool, valid_initialize: bool) -> SessionAction {
        if !has_id {
            if method == "notifications/initialized" && *self == Self::Negotiated {
                *self = Self::Ready;
            }
            return SessionAction::Ignore;
        }
        if method == "ping" {
            return SessionAction::Dispatch;
        }
        if method == "initialize" {
            if *self != Self::New {
                return SessionAction::Reject(-32600);
            }
            if !valid_initialize {
                return SessionAction::Reject(-32602);
            }
            *self = Self::Negotiated;
            return SessionAction::Initialize;
        }
        if method.starts_with("notifications/") {
            return SessionAction::Reject(-32600);
        }
        if *self != Self::Ready {
            return SessionAction::Reject(-32002);
        }
        SessionAction::Dispatch
    }
}

fn valid_ready_params(params: Option<&Value>) -> bool {
    params.is_none_or(|v| {
        v.as_object().is_some_and(|p| {
            p.iter().all(|(key, value)| key == "_meta" && value.is_object())
        })
    })
}

#[test]
fn ready_notification_accepts_only_optional_metadata() {
    assert!(valid_ready_params(None));
    for params in [json!({}), json!({"_meta":{"trace":"ok"}})] {
        assert!(valid_ready_params(Some(&params)));
    }
    for params in [Value::Null, json!([]), json!({"_meta":false}), json!({"name":"unexpected"})] {
        assert!(!valid_ready_params(Some(&params)));
    }
}

fn valid_initialize(params: Option<&Value>) -> bool {
    let Some(p) = params.and_then(Value::as_object) else {
        return false;
    };
    let nonempty_string = |v: Option<&Value>| {
        v.and_then(Value::as_str).is_some_and(|s| !s.is_empty())
    };
    nonempty_string(p.get("protocolVersion"))
        && p.get("capabilities").is_some_and(Value::is_object)
        && p.get("clientInfo").and_then(Value::as_object).is_some_and(|info| {
            nonempty_string(info.get("name")) && nonempty_string(info.get("version"))
        })
}

#[cfg(test)]
mod session_tests {
    use super::*;

    #[test]
    fn handshake_transitions_are_exhaustively_checked() {
        use Session::{Negotiated, New, Ready};
        use SessionAction::{Dispatch, Ignore, Initialize, Reject};
        for initial in [New, Negotiated, Ready] {
            for method in ["initialize", "notifications/initialized", "notifications/cancelled",
                           "ping", "tools/list", "tools/call", "other"] {
                for has_id in [false, true] {
                    for valid in [false, true] {
                        let mut state = initial;
                        let actual = state.admit(method, has_id, valid);
                        let expected = match (initial, method, has_id, valid) {
                            (Negotiated, "notifications/initialized", false, _) => (Ready, Ignore),
                            (_, _, false, _) => (initial, Ignore),
                            (_, "ping", true, _) => (initial, Dispatch),
                            (New, "initialize", true, true) => (Negotiated, Initialize),
                            (New, "initialize", true, false) => (New, Reject(-32602)),
                            (_, "initialize" | "notifications/initialized" | "notifications/cancelled", true, _) =>
                                (initial, Reject(-32600)),
                            (Ready, _, true, _) => (Ready, Dispatch),
                            _ => (initial, Reject(-32002)),
                        };
                        assert_eq!((state, actual), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn initialization_requires_client_metadata() {
        for params in [
            json!(null), json!({}), json!([]),
            json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{}}),
            json!({"protocolVersion":"2025-06-18","capabilities":[],"clientInfo":{"name":"test","version":"1"}}),
        ] {
            assert!(!valid_initialize(Some(&params)));
        }
        assert!(!valid_initialize(None));
        assert!(valid_initialize(Some(&json!({
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }))));
    }
}

pub fn serve(opts: ServeOptions) -> Result<()> {
    if (opts.allow_pr || opts.auto_refresh) && opts.root.is_none() {
        return Err("MCP execution options require an explicit root".into());
    }
    let mut catalog = configured_tools(opts.allow_pr, opts.root.is_some(), &opts.attach);
    let history = std::env::var_os("ATTO_INDEX_DIAGNOSTIC_HISTORY")
        .map(crate::diagnostic_editor::open_history).transpose()?;
    if history.is_some() {
        catalog.as_array_mut().unwrap().push(json!({
            "name":crate::diagnostic_editor::HISTORY,
            "description":"Latest 25 imported observations by canonical code from operator-configured history",
            "inputSchema":{"type":"object","properties":{"code":{"type":"string","maxLength":128},"backend":{"type":"string","maxLength":512}},"required":["code"],"additionalProperties":false}
        }));
    }
    let started_ms = crate::runs::now_ms();
    let mut hello = None;
    let mut log: Option<Recorder> = None;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut input = stdin.lock();
    let mut session = Session::New;
    loop {
        let mut line = Vec::new();
        loop {
            let buf = input.fill_buf().map_err(crate::err)?;
            if buf.is_empty() {
                if line.is_empty() {
                    if let Some(log) = log {
                        log.end("closed");
                    }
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
        let valid_id = id.as_ref().is_none_or(|id| id.is_string() || id.is_i64() || id.is_u64());
        if !req.is_object()
            || req.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || req.get("result").is_some()
            || req.get("error").is_some()
            || method.is_empty()
            || !valid_id
        {
            reply(&mut stdout, &Value::Null, Err((-32600, "invalid request".into())))
                .map_err(crate::err)?;
            continue;
        }
        if let Some(id) = &id {
            if log.as_ref().is_some_and(Recorder::revoked) {
                reply(&mut stdout, id, Err((DISCONNECTED, "this session was disconnected from the AttoIndex console; restart the MCP server to connect again".into())))
                    .map_err(crate::err)?;
                if let Some(log) = log {
                    log.end("disconnected");
                }
                return Ok(());
            }
            if let Some(log) = &log {
                log.request();
            }
        }
        if req.get("params").is_some_and(|p| !p.is_object()) {
            if let Some(id) = &id {
                reply(&mut stdout, id, Err((-32602, "invalid MCP parameters".into())))
                    .map_err(crate::err)?;
            }
            continue;
        }
        // A malformed notification must never transition Negotiated to Ready.
        if method == "notifications/initialized" && id.is_none()
            && !valid_ready_params(req.get("params"))
        {
            continue;
        }
        match session.admit(method, id.is_some(), valid_initialize(req.get("params"))) {
            SessionAction::Ignore => {
                // Only a client that finished the handshake counts as connected.
                if session == Session::Ready {
                    if let Some(params) = hello.take() {
                        log = Recorder::start(opts.agent_log, &opts.db, &params, opts.auto_refresh, opts.allow_pr, started_ms);
                    }
                }
                continue;
            }
            SessionAction::Reject(code) => {
                let message = match code {
                    -32002 => "MCP session is not initialized",
                    -32602 => "invalid initialization parameters",
                    _ => "invalid MCP session transition",
                };
                reply(&mut stdout, &id.unwrap_or(Value::Null), Err((code, message.into())))
                    .map_err(crate::err)?;
                continue;
            }
            SessionAction::Initialize | SessionAction::Dispatch => {}
        }
        let Some(id) = id else { continue };
        let mut call = None;
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": match req.pointer("/params/protocolVersion").and_then(Value::as_str) {Some("2025-03-26")=>"2025-03-26",_=>"2025-06-18"},
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "atto-index", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Compiler-derived semantic index of an AttoLang workspace. Prefer these tools over grep for: who calls X, how can execution reach file:LINE, which variables are related to V (across functions/actors), what conditions guard a line, what a change impacts. Answers carry coverage gaps and certainty; absence of an edge in a 'partial' function is not evidence of absence."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                Ok(json!({"tools": catalog}))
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
                call = Some((name.clone(), crate::runs::now_ms(), std::time::Instant::now()));
                let r = (|| -> Result<Value> {
                    if let Some(result) = crate::agent_profile::discovery_tool(&name, &args) {
                        return result;
                    }
                    admit_tool(&catalog, &name, &args)?;
                    if name == crate::diagnostic_editor::HISTORY {
                        return crate::diagnostic_editor::recent(history.as_ref().ok_or("history disabled")?, &args);
                    }
                    if name == "execute_aql" {
                        let query = crate::aql::parse(crate::aql::Service::Index, crate::aql::query_text(&args)?)?;
                        admit_tool(&catalog, &query.name, &query.args)?;
                    }
                    if [HIST_SUSPECTS, HIST_SEAMS, HIST_RESOLUTIONS, HIST_FN].contains(&name.as_str()) {
                        return hist_call(&opts, &name, &args);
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
                    if opts.auto_refresh && name != "atto_index_agent_evidence" && name != "atto_index_incident" {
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
                    let control = crate::QueryControl::new(
                        std::time::Instant::now() + std::time::Duration::from_secs(10),
                    );
                    let mut reply = call_tool_controlled(&store, opts.root.as_deref(), &name, &args, &control)?;
                    if name == ABOUT {
                        match &opts.root {
                            Some(root) if opts.allow_pr => {
                                let id = crate::code_map::identity(&Index::new(&store.conn), text(&args, "target")?)?;
                                crate::introduced::attach(root, &mut reply, &id);
                            }
                            _ => reply["history"] = json!({"known": false, "why": "reading Git needs serve --root and --allow-pr"}),
                        }
                    }
                    Ok(reply)
                })();
                Ok(tool_response(r))
            }
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        let answered = result.as_ref().is_ok_and(|r| r["isError"] != true);
        let (bytes, whole) = reply(&mut stdout, &id, result).map_err(crate::err)?;
        if method == "initialize" {
            hello = Some(req["params"].clone());
        }
        if let (Some(log), Some((name, at, begun))) = (&mut log, call) {
            // A name from the client is free text; only real tool names are stored.
            let known = catalog.as_array().is_some_and(|all| all.iter().any(|t| t["name"] == name.as_str()));
            log.call(if known { &name } else { "unknown tool" }, at, begun.elapsed(), answered && whole, bytes);
        }
    }
}

/// JSON-RPC code of the last reply to a client the operator disconnected.
const DISCONNECTED: i64 = -32010;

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
