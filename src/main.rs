//! `atto-index` CLI. Run `atto-index help` for usage.

mod local_web;
use std::path::PathBuf;
use std::process::ExitCode;

use atto_index::{mcp, store::Store, update};
use serde_json::{json, Value};

const USAGE: &str = "\
atto-index: incremental, compiler-native semantic index for AttoLang

USAGE
  atto-index agent-profile       Print the strict v1 catalog (not compliance).
  atto-index agent-validate ENTRIES_JSON   Validate extracted [agent] pairs.
  atto-index agent-diagnostics REQUEST_JSON   Inspect declared compiler diagnostics.
  atto-index agent-return-clauses REQUEST_JSON|-   Inspect declared return-clause facts (bounded stdin with -).
  atto-index agent-edit-preview REQUEST_JSON   Preview a byte-bound repair.
  atto-index agent-edit-recheck REQUEST_JSON   Correlate declared compiler recheck.
  atto-index agent-edit-observation REQUEST_JSON   Correlate externally observed execution.
  atto-index agent-scalar-rewrite REQUEST_JSON   Correlate declared accepted scalar rewrite comparison.
  atto-index agent-scalar-runtime REQUEST_JSON   Correlate declared runtime witnesses.
  atto-index agent-scalar-call-footprint REQUEST_JSON   Correlate resolved scalar call footprint.
  atto-index agent-evidence STATIC_DB REQUEST_JSON [RUNTIME_DB]   Correlate declared evidence.
  atto-index error-flow query DB REQUEST.json\n  atto-index error-flow publish-path DB REQUEST.json PATH.tsv\n  atto-index error-flow publish DB UNIT PROFILE GENERATION PRIOR_GRAPH_OR_none SITES.tsv CALLS.tsv\n      Operator-local partial error inventory; no proof authority.\n  atto-index pr affected-sites STATIC_DB RUNTIME_DB REQUEST_JSON\n  atto-index pr snapshot DB\n  atto-index pr --base REF --head REF [--repo DIR] [--attoc PATH]\n  atto-index pr --pr N [--remote NAME] [--repo DIR] [--attoc PATH]\n  atto-index pr delta A_DB B_DB H_DB A_ID B_ID H_ID\n  atto-index pr candidate A_DB B_DB H_DB M_DB A_ID B_ID H_ID M_ID\n  atto-index update [ROOT] [--db PATH] [--attoc PATH] [--jobs N] [--force]
      Re-index only changed .atto units under ROOT (default .), delete removed ones.
  atto-index parity-declarations SOURCE LEFT.jsonl RIGHT.jsonl
  atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto
      Compare declared full position-free facts against exact source bytes.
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

// Reserved local subcommands never fall through to Git/attoc execution.
fn local_pr_mode(raw: &[String]) -> bool {
    raw.first().map(String::as_str) == Some("pr")
        && matches!(raw.get(1).map(String::as_str), Some("snapshot" | "delta" | "candidate" | "affected-sites"))
}

// Validate the execution-capable lane before any Git or compiler call.
fn validate_git_pr(raw: &[String]) -> Result<(), String> {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let mut args = raw.iter().skip(1);
    while let Some(flag) = args.next() {
        if !matches!(flag.as_str(), "--repo" | "--base" | "--head" | "--pr" |
            "--remote" | "--cache" | "--attoc" | "--runtime" | "--depth")
            || !seen.insert(flag.as_str()) {
            return Err(format!("invalid or duplicate PR flag: {flag}"));
        }
        let value = args.next().ok_or("missing PR flag value")?;
        if value.is_empty() || value.starts_with('-') {
            return Err("empty or option-like PR flag value".into());
        }
        match flag.as_str() {
            "--base" | "--head" | "--remote" if !atto_index::pr::valid_ref(value) =>
                return Err("invalid Git ref or remote".into()),
            "--pr" if !value.bytes().all(|b| b.is_ascii_digit()) ||
                value.parse::<u64>().ok().filter(|n| *n > 0).is_none() =>
                return Err("invalid PR number".into()),
            "--depth" if value.parse::<usize>().is_err() =>
                return Err("invalid PR depth".into()),
            _ => {}
        }
    }
    let number = seen.contains("--pr");
    let base = seen.contains("--base");
    let head = seen.contains("--head");
    if (number && !base && !head) || (!number && base && head && !seen.contains("--remote")) {
        Ok(())
    } else {
        Err("choose exactly --pr N or --base REF --head REF".into())
    }
}

// Operator-local file I/O only; never called from MCP.
fn bounded_error_file(path:&str,max:usize)->Result<Vec<u8>,String>{
    use std::io::Read;
    let file=std::fs::File::open(path).map_err(|e|e.to_string())?;
    if !file.metadata().map_err(|e|e.to_string())?.is_file(){
        return Err("error-flow input must be a regular file".into());
    }
    let mut bytes=Vec::new();
    file.take((max+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>max{return Err("error-flow input exceeds budget".into());}
    Ok(bytes)
}
fn error_flow_local(raw:&[String])->Result<Value,String>{
    use atto_index::{error_query,error_inventory_store};
    if raw.iter().skip(1).any(|a|a.is_empty()||a.starts_with('-')){
        return Err("error-flow requires exact positional arguments".into());
    }
    match raw.get(1).map(String::as_str){
        Some("query") if raw.len()==4=>{
            let request:Value=serde_json::from_slice(&bounded_error_file(&raw[3],65536)?)
                .map_err(|e|e.to_string())?;
            let store=Store::open_readonly(std::path::Path::new(&raw[2]))?;
            error_query::query(&store,&request)
        }
        Some("publish-obligations") if raw.len()==5=>{
            let request:Value=serde_json::from_slice(&bounded_error_file(&raw[3],65536)?)
                .map_err(|e|e.to_string())?;
            let wire=bounded_error_file(&raw[4],65536)?;
            let db=std::path::Path::new(&raw[2]);
            if !db.is_file(){return Err("existing index database required".into());}
            let mut store=Store::open(db)?;
            error_query::publish_obligations_local(&mut store,&request,&wire)
        }
        Some("publish-sparse-obligations") if raw.len()==5=>{
            let request:Value=serde_json::from_slice(&bounded_error_file(&raw[3],65536)?)
                .map_err(|e|e.to_string())?;
            let wire=bounded_error_file(&raw[4],64*1024)?;
            let db=std::path::Path::new(&raw[2]);
            if !db.is_file(){return Err("existing index database required".into());}
            let mut store=Store::open(db)?;
            error_query::publish_sparse_obligations_local(&mut store,&request,&wire)
        }
        Some("publish-path") if raw.len()==5=>{
            let request:Value=serde_json::from_slice(&bounded_error_file(&raw[3],65536)?)
                .map_err(|e|e.to_string())?;
            let wire=bounded_error_file(&raw[4],512*1024)?;
            let db=std::path::Path::new(&raw[2]);
            if !db.is_file(){return Err("existing index database required".into());}
            let mut store=Store::open(db)?;
            error_query::publish_path_local(&mut store,&request,&wire)
        }
        Some("publish") if raw.len()==9=>{
            let profile=error_query::profile(&raw[4])?;
            let generation=raw[5].parse::<i64>().map_err(|_|"invalid generation")?;
            if generation<0 || generation.to_string()!=raw[5]{
                return Err("expected canonical nonnegative generation".into());
            }
            let prior=if raw[6]=="none"{None}else{Some(error_query::digest(&raw[6])?)};
            let sites=bounded_error_file(&raw[7],3*1024*1024)?;
            let calls=bounded_error_file(&raw[8],512*1024)?;
            // Refuse to create an empty database by typo.
            let db=std::path::Path::new(&raw[2]);
            if !db.is_file(){return Err("existing index database required".into());}
            let mut store=Store::open(db)?;
            let receipt=error_inventory_store::publish(&mut store,&raw[3],profile,generation,prior,&sites,&calls)?;
            Ok(json!({"status":"PARTIAL","unit":raw[3],"profile":raw[4],
                "generation":receipt.generation,"graph_sha256":receipt.graph_sha256,
                "changed":receipt.changed,"complete":false,"proof_available":false,
                "unknown_remainder":true}))
        }
        _=>Err("usage: atto-index error-flow query DB REQUEST.json | error-flow publish-path DB REQUEST.json PATH.tsv | error-flow publish-obligations DB REQUEST.json OBLIGATIONS.tsv | error-flow publish-sparse-obligations DB REQUEST.json OBLIGATIONS.tsv | error-flow publish DB UNIT PROFILE GENERATION PRIOR_GRAPH_OR_none SITES.tsv CALLS.tsv".into())
    }
}

fn run() -> Result<Value, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str)==Some("error-flow"){return error_flow_local(&raw);}
    if raw.first().map(String::as_str) == Some("agent-profile") {
        if raw.len() != 1 {
            return Err("usage: atto-index agent-profile".into());
        }
        return atto_index::agent_profile::catalog();
    }
    if raw.first().map(String::as_str) == Some("agent-validate") {
        if raw.len() != 2 {
            return Err("usage: atto-index agent-validate ENTRIES_JSON".into());
        }
        return atto_index::agent_profile::validate_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-scalar-call-footprint") {
        if raw.len()!=2{return Err("usage: atto-index agent-scalar-call-footprint REQUEST_JSON".into());}
        return atto_index::agent_scalar_rewrite::correlate_footprint_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-scalar-runtime") {
        if raw.len() != 2 { return Err("usage: atto-index agent-scalar-runtime REQUEST_JSON".into()); }
        return atto_index::agent_scalar_rewrite::correlate_runtime_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-scalar-rewrite") {
        if raw.len() != 2 { return Err("usage: atto-index agent-scalar-rewrite REQUEST_JSON".into()); }
        return atto_index::agent_scalar_rewrite::correlate_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-edit-observation") {
        if raw.len() != 2 { return Err("usage: atto-index agent-edit-observation REQUEST_JSON".into()); }
        return atto_index::agent_edit_plan::correlate_observation_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-edit-recheck") {
        if raw.len() != 2 { return Err("usage: atto-index agent-edit-recheck REQUEST_JSON".into()); }
        return atto_index::agent_edit_plan::recheck_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-edit-preview") {
        if raw.len() != 2 { return Err("usage: atto-index agent-edit-preview REQUEST_JSON".into()); }
        return atto_index::agent_edit_plan::preview_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-return-clauses") {
        if raw.len() != 2 { return Err("usage: atto-index agent-return-clauses REQUEST_JSON|-".into()); }
        if raw[1] == "-" {
            // Avoid OS argv length limits and exposing source in process arguments.
            // Do not open a path or refresh the index. Bound bytes before UTF-8/JSON.
            use std::io::Read as _;
            const LIMIT: usize = 512 * 1024;
            let mut bytes = Vec::new();
            std::io::stdin().lock().take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() > LIMIT {
                return Err("return-clause request exceeds 512 KiB".into());
            }
            let request = String::from_utf8(bytes).map_err(|_| "invalid UTF-8 return-clause request")?;
            return atto_index::agent_profile::inspect_return_clauses_json(&request);
        }
        return atto_index::agent_profile::inspect_return_clauses_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-diagnostics") {
        if raw.len() != 2 {
            return Err("usage: atto-index agent-diagnostics REQUEST_JSON".into());
        }
        return atto_index::agent_diagnostics::inspect_json(&raw[1]);
    }
    if raw.first().map(String::as_str) == Some("agent-evidence") {
        if !matches!(raw.len(), 3 | 4) || raw.iter().skip(1).any(|v| v.is_empty() || v.starts_with('-')) {
            return Err("usage: atto-index agent-evidence STATIC_DB REQUEST_JSON [RUNTIME_DB]".into());
        }
        let store = Store::open_readonly(std::path::Path::new(&raw[1]))?;
        if let Some(runtime) = raw.get(3) {
            store.attach_readonly("runtime", std::path::Path::new(runtime))?;
        }
        return atto_index::agent_evidence::assess_json(&store, &raw[2]);
    }
    // Strict local PR evidence commands: no arbitrary flags, Git fetch or execution.
    if local_pr_mode(&raw) {
        if raw.iter().skip(2).any(|v| v.is_empty() || v.starts_with('-')) {
            return Err("invalid positional PR evidence argument".into());
        }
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
            Some("affected-sites") if raw.len()==5 => {
                use std::io::Read;
                let mut bytes=Vec::new();
                std::fs::File::open(&raw[4]).map_err(|e|e.to_string())?
                    .take(8*1024*1024+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
                if bytes.len()>8*1024*1024{return Err("request too large".into());}
                let request:Value=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
                let store=Store::open_readonly(std::path::Path::new(&raw[2]))?;
                store.attach_readonly("runtime",std::path::Path::new(&raw[3]))?;
                atto_index::coverage::pr_affected_sites(&store,&request)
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
    if raw.first().map(String::as_str) == Some("pr") {
        validate_git_pr(&raw)?;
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
        "parity-source" => {
            if a.pos.len() != 4 || !a.flags.is_empty() {
                return Err("usage: atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto".into());
            }
            use std::io::Read;
            fn bounded(path:&str,max:usize)->Result<Vec<u8>,String>{
                let mut bytes=Vec::new();
                std::fs::File::open(path).map_err(|e|e.to_string())?
                    .take((max+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
                if bytes.len()>max{return Err("parity input exceeds budget".into());}
                Ok(bytes)
            }
            let l=String::from_utf8(bounded(&need(1,"LEFT.jsonl")?,64*1024*1024)?).map_err(|e|e.to_string())?;
            let r=String::from_utf8(bounded(&need(2,"RIGHT.jsonl")?,64*1024*1024)?).map_err(|e|e.to_string())?;
            let src=bounded(&need(3,"SOURCE.atto")?,16*1024*1024)?;
            let v=atto_index::parity::compare_source_bound(&l,&r,&src)?;
            if v["source_bound_profile_match"]!=true{
                println!("{}",serde_json::to_string_pretty(&v).unwrap_or_default());
                return Err("source-bound parity profile mismatch".into());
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
                "coverage-links" => (
                    "atto_index_coverage_links",
                    json!({"map_id":need(1,"MAP_ID")?,"after":p(2).map(|v|v.parse::<i64>()).transpose().map_err(|e|e.to_string())?.unwrap_or(-1)}),
                ),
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

#[cfg(test)]
mod pr_dispatch_tests {
    use super::*;
    fn args(s: &[&str]) -> Vec<String> { s.iter().map(|v| v.to_string()).collect() }
    #[test]
    fn reserved_evidence_commands_never_select_git_lane() {
        for cmd in ["snapshot", "delta", "candidate"] {
            for suffix in [vec![], vec!["--pr", "42"], vec!["db"], vec!["--base", "main", "--head", "feature"]] {
                let mut a = vec!["pr", cmd];
                a.extend(suffix);
                assert!(local_pr_mode(&args(&a)));
                assert!(validate_git_pr(&args(&a)).is_err());
            }
        }
    }
    #[test]
    fn git_pr_admission_is_exclusive_and_strict() {
        let flags = [("--pr", "42"), ("--base", "main"), ("--head", "feature"), ("--remote", "origin")];
        for mask in 0..16 {
            let mut a = vec!["pr"];
            for (i, (k,v)) in flags.iter().enumerate() {
                if mask & (1 << i) != 0 { a.extend([*k,*v]); }
            }
            let expected = matches!(mask, 1 | 6 | 9);
            assert_eq!(validate_git_pr(&args(&a)).is_ok(), expected, "{a:?}");
            assert!(!local_pr_mode(&args(&a)));
        }
        for bad in [
            vec!["pr","--pr","0"], vec!["pr","--pr","-1"], vec!["pr","--pr","42","--pr","43"],
            vec!["pr","--pr","42","--unknown","x"], vec!["pr","--pr","42","--repo"],
            vec!["pr","--base","main","--head","--pr"], vec!["pr","--pr","42","--depth","no"],
            vec!["pr","--pr","42","surprise"],
        ] { assert!(validate_git_pr(&args(&bad)).is_err(), "{bad:?}"); }
    }
}
