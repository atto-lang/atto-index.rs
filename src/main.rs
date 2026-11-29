//! `atto-index` CLI. Run `atto-index help` for usage.

mod local_web;
use std::path::PathBuf;
use std::process::ExitCode;

use atto_index::{mcp, store::Store, update};
use serde_json::{json, Value};

const USAGE: &str = "\
atto-index: incremental, compiler-native semantic index for AttoLang

USAGE
  atto-index pr snapshot DB\n  atto-index pr delta A_DB B_DB H_DB A_ID B_ID H_ID\n  atto-index pr candidate A_DB B_DB H_DB M_DB A_ID B_ID H_ID M_ID\n  atto-index update [ROOT] [--db PATH] [--attoc PATH] [--jobs N] [--force]
      Re-index only changed .atto units under ROOT (default .), delete removed ones.
  atto-index parity-declarations SOURCE LEFT.jsonl RIGHT.jsonl
  atto-index ingest FACTS.jsonl... [--db PATH] [--source FILE]
      Ingest atto-index-facts-v1 files produced by `attoc --index`.
  atto-index serve --mcp [--db PATH] [--root DIR] [--auto-refresh] [--attoc PATH] [--attach NAME=DB]
      Read-only MCP server on stdio.\n  atto index serve [--db PATH] [--port PORT] [--attach runtime=DB]\n      Local web console.\n  atto index aql AQL [--db PATH] [--attach runtime=DB]
  atto-index <tool> [ARGS...] [--db PATH] [--json]
      Run one query and print JSON. Tools and their positional args:
        resolve TARGET | describe TARGET | refs TARGET | callers TARGET [DEPTH]
        callees TARGET [DEPTH] | paths TO [--from F] [--avoid F]... [--max N]
        conditions FILE:LINE | related TARGET [up|down|both] | origin TARGET
        descendants TARGET | slice FILE:LINE [backward|forward] | effects TARGET
        actors [NAME] | impact TARGET | context TARGET [TASK] [MAX_TOKENS]
        status [ROOT] | query SQL | aql QUERY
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
        "--port",
        "--attoc",
        "--jobs",
        "--root",
        "--from",
        "--avoid",
        "--max",
        "--source",
        "--attach",
        "--compiler-git-sha",
        "--repo",
        "--base",
        "--head",
        "--pr",
        "--remote",
        "--cache",
        "--runtime",
        "--depth",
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
            Some("analyze") => {
                // Local-only, independently pinned full commit IDs. The GitHub
                // adapter resolves live metadata separately; never silently fetch.
                let mut flags=std::collections::BTreeMap::new();
                for pair in raw[2..].chunks(2) {
                    if pair.len()!=2 || !matches!(pair[0].as_str(),"--repo"|"--base"|"--head"|"--attoc"|"--cache") ||
                        pair[1].is_empty() || flags.insert(pair[0].as_str(),pair[1].as_str()).is_some() {
                        return Err("usage: atto-index pr analyze --repo DIR --base OID --head OID --attoc PATH --cache DIR".into());
                    }
                }
                let get=|k:&str| flags.get(k).copied().ok_or_else(||format!("missing {k}"));
                let oid=|k:&str| -> Result<String,String> {
                    let s=get(k)?;
                    if !matches!(s.len(),40|64) || !s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) ||
                        s.bytes().all(|b|b==b'0') {
                        return Err("full lowercase Git object ID required".into());
                    }
                    Ok(s.to_owned())
                };
                let base=oid("--base")?;
                let head=oid("--head")?;
                if base.len()!=head.len(){return Err("mixed Git object formats".into());}
                atto_index::pr::analyze(&atto_index::pr::PrOptions{
                    repo:PathBuf::from(get("--repo")?),base,head,
                    attoc:PathBuf::from(get("--attoc")?),cache:PathBuf::from(get("--cache")?),
                    runtime:None,impact_depth:3
                })
            }
            Some("snapshot") if raw.len()==3 => {
                atto_index::coverage::pr_snapshot(&Store::open_readonly(std::path::Path::new(&raw[2]))?)
            }
            Some("delta") if raw.len()==8 => {
                let ancestor=Store::open_readonly(std::path::Path::new(&raw[2]))?;
                let base=Store::open_readonly(std::path::Path::new(&raw[3]))?;
                let head=Store::open_readonly(std::path::Path::new(&raw[4]))?;
                atto_index::coverage::pr_delta(&ancestor,&base,&head,[&raw[5],&raw[6],&raw[7]])
            }
            Some("candidate") if raw.len()==10 => {
                let ancestor=Store::open_readonly(std::path::Path::new(&raw[2]))?;
                let base=Store::open_readonly(std::path::Path::new(&raw[3]))?;
                let head=Store::open_readonly(std::path::Path::new(&raw[4]))?;
                let candidate=Store::open_readonly(std::path::Path::new(&raw[5]))?;
                atto_index::coverage::pr_candidate(&ancestor,&base,&head,&candidate,[&raw[6],&raw[7],&raw[8],&raw[9]])
            }
            _=>Err("usage: atto-index pr snapshot DB | pr delta A_DB B_DB H_DB A_ID B_ID H_ID | pr candidate A_DB B_DB H_DB M_DB A_ID B_ID H_ID M_ID".into())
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
        "pr" => {
            let repo = PathBuf::from(a.get("--repo").unwrap_or("."));
            let (base, head) = match a.get("--pr") {
                Some(n) => pr_refs(&repo, n, a.get("--remote").unwrap_or("origin"))?,
                None => (
                    a.get("--base")
                        .ok_or("pr: --base REF --head REF (or --pr N)")?
                        .to_string(),
                    a.get("--head")
                        .ok_or("pr: --base REF --head REF (or --pr N)")?
                        .to_string(),
                ),
            };
            atto_index::pr::analyze(&atto_index::pr::PrOptions {
                cache: a
                    .get("--cache")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| repo.join(".atto").join("index").join("pr-cache")),
                repo,
                base,
                head,
                attoc: a
                    .get("--attoc")
                    .map(PathBuf::from)
                    .unwrap_or_else(update::default_attoc),
                runtime: a.get("--runtime").map(PathBuf::from),
                impact_depth: a.get("--depth").and_then(|d| d.parse().ok()).unwrap_or(3),
            })
        }
        "parity-declarations" => {
            if a.pos.len() != 4 || !a.flags.is_empty() {
                return Err("usage: atto-index parity-declarations SOURCE LEFT.jsonl RIGHT.jsonl".into());
            }
            let source = std::fs::read(need(1, "SOURCE")?).map_err(|e| e.to_string())?;
            let l = std::fs::read_to_string(need(2, "LEFT.jsonl")?).map_err(|e| e.to_string())?;
            let r = std::fs::read_to_string(need(3, "RIGHT.jsonl")?).map_err(|e| e.to_string())?;
            let v = atto_index::parity::compare_declarations(&source, &l, &r)?;
            if v["equal"] != true {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                return Err("declaration facts differ".into());
            }
            Ok(v)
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
                if a.pos.len()!=1{return Err("unexpected serve argument".into());}
                let mut seen=std::collections::HashSet::new();
                for (flag,value) in &a.flags{
                    if !matches!(flag.as_str(),"--db"|"--root"|"--port"|"--attach")||value.is_none()||(flag!="--attach"&&!seen.insert(flag)){return Err(format!("unsupported or duplicate web flag {flag}"));}
                }
                let root=PathBuf::from(a.get("--root").unwrap_or("."));
                let store=Store::open_readonly(&db_for(&root))?;
                for spec in a.all("--attach"){
                    let (alias,path)=spec.split_once('=').ok_or("invalid --attach")?;
                    store.attach_readonly(alias,std::path::Path::new(path))?;
                }
                let port=a.get("--port").unwrap_or("7402").parse::<u16>().map_err(|_|"invalid port")?;
                local_web::serve(port,"AttoIndex",atto_index::web_queries::schema(),|q|atto_index::web_queries::query(&store,q))?;
                return Ok(Value::Null);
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
                allow_pr: a.has("--allow-pr"),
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
                "aql" => { return mcp::call_tool(&store, None, "execute_aql", &json!({"query":need(1,"QUERY")?})); }
                "aql-preview" => return atto_index::web_queries::query(&store,&need(1,"AQL")?),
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

/// Resolve a GitHub PR number to (base, head) refs using the local git and
/// gh logins only: `gh pr view` for the base branch name, then
/// `git fetch <remote> pull/N/head` into refs/atto-index/pr/N. No tokens are
/// read or passed by this tool.
fn pr_refs(repo: &std::path::Path, n: &str, remote: &str) -> Result<(String, String), String> {
    if !n.chars().all(|c| c.is_ascii_digit()) || n.is_empty() {
        return Err(format!("--pr must be a number, got '{n}'"));
    }
    if !atto_index::pr::valid_ref(remote) {
        return Err("invalid --remote".into());
    }
    let out = std::process::Command::new("gh")
        .current_dir(repo)
        .args([
            "pr",
            "view",
            n,
            "--json",
            "baseRefName",
            "-q",
            ".baseRefName",
        ])
        .output()
        .map_err(|e| format!("gh: {e}"))?;
    let base = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || !atto_index::pr::valid_ref(&base) {
        return Err(format!(
            "gh pr view {n} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let head_ref = format!("refs/atto-index/pr/{n}");
    let base_ref = format!("refs/atto-index/pr/{n}-base");
    let st = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "fetch",
            "-q",
            remote,
            &format!("+pull/{n}/head:{head_ref}"),
            &format!("+refs/heads/{base}:{base_ref}"),
        ])
        .status()
        .map_err(|e| format!("git fetch: {e}"))?;
    if !st.success() {
        return Err(format!("git fetch of PR {n} failed"));
    }
    Ok((base_ref, head_ref))
}
