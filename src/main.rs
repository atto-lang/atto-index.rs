//! `atto-index` CLI. Run `atto-index help` for usage.

use std::path::PathBuf;
use std::process::ExitCode;

use atto_index::{mcp, store::Store, update};
use serde_json::{json, Value};

const USAGE: &str = "\
atto-index: incremental, compiler-native semantic index for AttoLang

USAGE
  atto-index pr snapshot DB\n  atto-index pr delta A_DB B_DB H_DB A_ID B_ID H_ID\n  atto-index update [ROOT] [--db PATH] [--attoc PATH] [--jobs N] [--force]
      Re-index only changed .atto units under ROOT (default .), delete removed ones.
  atto-index ingest FACTS.jsonl... [--db PATH] [--source FILE]
      Ingest atto-index-facts-v1 files produced by `attoc --index`.
  atto-index serve --mcp [--db PATH] [--root DIR] [--auto-refresh] [--attoc PATH] [--attach NAME=DB]
      Read-only MCP server on stdio.
  atto-index <tool> [ARGS...] [--db PATH] [--json]
      Run one query and print JSON. Tools and their positional args:
        resolve TARGET | describe TARGET | refs TARGET | callers TARGET [DEPTH]
        callees TARGET [DEPTH] | paths TO [--from F] [--avoid F]... [--max N]
        conditions FILE:LINE | related TARGET [up|down|both] | origin TARGET
        descendants TARGET | slice FILE:LINE [backward|forward] | effects TARGET
        actors [NAME] | impact TARGET | context TARGET [TASK] [MAX_TOKENS]
        status [ROOT] | query SQL
  Default DB: ROOT/.atto/index/static.sqlite (ROOT = . for queries).
  ATTOC env var selects the compiler when --attoc is not given.
";

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

fn parse(raw: Vec<String>) -> Args {
    let takes = [
        "--db",
        "--attoc",
        "--jobs",
        "--root",
        "--from",
        "--avoid",
        "--max",
        "--source",
        "--attach",
        "--compiler-git-sha",
    ];
    let mut pos = Vec::new();
    let mut flags = Vec::new();
    let mut it = raw.into_iter();
    while let Some(a) = it.next() {
        if takes.contains(&a.as_str()) {
            let v = it.next();
            flags.push((a, v));
        } else if a.starts_with("--") {
            flags.push((a, None));
        } else {
            pos.push(a);
        }
    }
    Args { pos, flags }
}

impl Args {
    fn get(&self, k: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(f, _)| f == k)
            .and_then(|(_, v)| v.as_deref())
    }
    fn all(&self, k: &str) -> Vec<String> {
        self.flags
            .iter()
            .filter(|(f, _)| f == k)
            .filter_map(|(_, v)| v.clone())
            .collect()
    }
    fn has(&self, k: &str) -> bool {
        self.flags.iter().any(|(f, _)| f == k)
    }
}

fn run() -> Result<Value, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    // Strict local PR evidence commands: no arbitrary flags, Git fetch or execution.
    if raw.first().map(String::as_str)==Some("pr") {
        return match raw.get(1).map(String::as_str) {
            Some("snapshot") if raw.len()==3 => {
                atto_index::coverage::pr_snapshot(&Store::open_readonly(std::path::Path::new(&raw[2]))?)
            }
            Some("delta") if raw.len()==8 => {
                let ancestor=Store::open_readonly(std::path::Path::new(&raw[2]))?;
                let base=Store::open_readonly(std::path::Path::new(&raw[3]))?;
                let head=Store::open_readonly(std::path::Path::new(&raw[4]))?;
                atto_index::coverage::pr_delta(&ancestor,&base,&head,[&raw[5],&raw[6],&raw[7]])
            }
            _=>Err("usage: atto-index pr snapshot DB | pr delta A_DB B_DB H_DB A_ID B_ID H_ID".into())
        };
    }
    let a = parse(raw);
    let Some(cmd) = a.pos.first().cloned() else {
        print!("{USAGE}");
        return Ok(Value::Null);
    };
    let p = |i: usize| a.pos.get(i).cloned();
    let need = |i: usize, what: &str| {
        a.pos
            .get(i)
            .cloned()
            .ok_or_else(|| format!("{cmd}: missing {what}\n\n{USAGE}"))
    };
    let db_for = |root: &std::path::Path| {
        a.get("--db")
            .map(PathBuf::from)
            .unwrap_or_else(|| update::default_db(root))
    };
    match cmd.as_str() {
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(Value::Null)
        }
        "update" => {
            let root = PathBuf::from(p(1).unwrap_or_else(|| ".".into()));
            let mut store = Store::open(&db_for(&root))?;
            update::update(
                &mut store,
                &update::UpdateOptions {
                    root,
                    attoc: a
                        .get("--attoc")
                        .map(PathBuf::from)
                        .unwrap_or_else(update::default_attoc),
                    jobs: a
                        .get("--jobs")
                        .and_then(|j| j.parse().ok())
                        .unwrap_or_else(|| {
                            std::thread::available_parallelism()
                                .map(|n| n.get())
                                .unwrap_or(4)
                        }),
                    force: a.has("--force"),
                    compiler_git_sha: a.get("--compiler-git-sha").map(str::to_string),
                },
            )
        }
        "parity" => {
            let l = std::fs::read_to_string(need(1, "LEFT.jsonl")?).map_err(|e| e.to_string())?;
            let r = std::fs::read_to_string(need(2, "RIGHT.jsonl")?).map_err(|e| e.to_string())?;
            let v = atto_index::parity::compare(&l, &r)?;
            if v["equal"] != true {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                return Err("facts differ (see only_left / only_right)".into());
            }
            Ok(v)
        }
        "ingest" => {
            let mut store = Store::open(&db_for(std::path::Path::new(".")))?;
            let mut done = Vec::new();
            for f in a.pos.iter().skip(1) {
                let src = a
                    .get("--source")
                    .map(std::fs::read_to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let s = atto_index::ingest::ingest_file(
                    &mut store,
                    std::path::Path::new(f),
                    src.as_deref(),
                    0,
                    0,
                )?;
                done.push(json!({"unit": s.path, "rows": s.rows, "generation": s.generation}));
            }
            Ok(json!({"ingested": done}))
        }
        "serve" => {
            if !a.has("--mcp") {
                return Err("serve: only --mcp is supported".into());
            }
            let root = a.get("--root").map(PathBuf::from);
            let db = a.get("--db").map(PathBuf::from).unwrap_or_else(|| {
                update::default_db(root.as_deref().unwrap_or(std::path::Path::new(".")))
            });
            let attach = a
                .all("--attach")
                .into_iter()
                .filter_map(|s| {
                    s.split_once('=')
                        .map(|(n, p)| (n.to_string(), PathBuf::from(p)))
                })
                .collect();
            mcp::serve(mcp::ServeOptions {
                db,
                root,
                auto_refresh: a.has("--auto-refresh"),
                attoc: a
                    .get("--attoc")
                    .map(PathBuf::from)
                    .unwrap_or_else(update::default_attoc),
                attach,
            })?;
            Ok(Value::Null)
        }
        tool => {
            let root = PathBuf::from(".");
            let store = Store::open_readonly(&db_for(&root))?;
            for (alias, path) in a.all("--attach").iter().filter_map(|s| s.split_once('=')) {
                store.attach_readonly(alias, std::path::Path::new(path))?;
            }
            let (name, args) = match tool {
                "resolve" => ("atto_index_resolve", json!({"target": need(1, "TARGET")?})),
                "describe" => ("atto_index_describe", json!({"target": need(1, "TARGET")?})),
                "refs" | "references" => (
                    "atto_index_references",
                    json!({"target": need(1, "TARGET")?}),
                ),
                "callers" => (
                    "atto_index_callers",
                    json!({"target": need(1, "TARGET")?, "depth": p(2).and_then(|d| d.parse::<u64>().ok()).unwrap_or(3)}),
                ),
                "callees" => (
                    "atto_index_callees",
                    json!({"target": need(1, "TARGET")?, "depth": p(2).and_then(|d| d.parse::<u64>().ok()).unwrap_or(3)}),
                ),
                "paths" => (
                    "atto_index_paths",
                    json!({"to": need(1, "TO")?, "from": a.get("--from"), "avoid": a.all("--avoid"),
                    "max_paths": a.get("--max").and_then(|m| m.parse::<u64>().ok()).unwrap_or(10)}),
                ),
                "conditions" => (
                    "atto_index_conditions",
                    json!({"at": need(1, "FILE:LINE")?}),
                ),
                "related" => (
                    "atto_index_related",
                    json!({"target": need(1, "TARGET")?, "direction": p(2).unwrap_or_else(|| "both".into())}),
                ),
                "origin" => (
                    "atto_index_related",
                    json!({"target": need(1, "TARGET")?, "direction": "up"}),
                ),
                "descendants" => (
                    "atto_index_related",
                    json!({"target": need(1, "TARGET")?, "direction": "down"}),
                ),
                "slice" => (
                    "atto_index_slice",
                    json!({"at": need(1, "FILE:LINE")?, "direction": p(2).unwrap_or_else(|| "backward".into())}),
                ),
                "effects" => ("atto_index_effects", json!({"target": need(1, "TARGET")?})),
                "actors" => ("atto_index_actors", json!({"name": p(1)})),
                "impact" => ("atto_index_impact", json!({"target": need(1, "TARGET")?})),
                "context" => (
                    "atto_index_context",
                    json!({"target": need(1, "TARGET")?, "task": p(2).unwrap_or_else(|| "general".into()),
                    "max_tokens": p(3).and_then(|m| m.parse::<u64>().ok()).unwrap_or(6000)}),
                ),
                "coverage-manifest" => ("atto_index_coverage_manifest", json!({})),
                "coverage-maps" => ("atto_index_coverage_maps", json!({})),
                "coverage-gaps" => (
                    "atto_index_coverage_gaps",
                    json!({"map_id":need(1,"MAP_ID")?,"after":p(2).map(|v|v.parse::<i64>()).transpose().map_err(|e|e.to_string())?.unwrap_or(-1)}),
                ),
                "status" => {
                    let r = p(1).map(PathBuf::from);
                    return mcp::call_tool(&store, r.as_deref(), "atto_index_status", &json!({}));
                }
                "query" | "sql" => {
                    return atto_index::query::Index::new(&store.conn).sql(&need(1, "SQL")?, 200)
                }
                other => return Err(format!("unknown command '{other}'\n\n{USAGE}")),
            };
            mcp::call_tool(&store, None, name, &args)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(Value::Null) => ExitCode::SUCCESS,
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("atto-index: {e}");
            ExitCode::from(1)
        }
    }
}
