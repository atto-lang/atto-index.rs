//! `atto-index` CLI. Run `atto-index help` for usage.

#[path = "../../src/local_web.rs"]
mod local_web;
mod run_cli;
#[path = "../../src/vector_cli.rs"]
mod vector_cli;
use std::path::PathBuf;
use std::process::ExitCode;

use atto_index::{
    agents::AgentLog,
    console::{self, Console},
    mcp,
    store::Store,
    update,
};
use serde_json::{json, Value};

const USAGE: &str = "\
atto-index: incremental, compiler-native semantic index for AttoLang

USAGE
  atto-index diagnostics DB REQUEST.json | errors-at DB UNIT LINE | error DB CODE
  atto-index scalar-impact --graph OLD NEW                     Explain changes across two oresc build receipts.
  atto-index scalar-impact --save-graph DB OLD                 Save a checked build receipt.
  atto-index scalar-impact --from-graph DB ID NEW              Compare against a saved build receipt.
  atto-index scalar-impact BEFORE_JSON AFTER_JSON CALLERS_JSON   Plan native scalar caller invalidation.
  atto-index scalar-impact --save DB BEFORE_JSON CALLERS_JSON   Save a validated snapshot.
  atto-index scalar-impact --from DB SNAPSHOT AFTER_JSON        Plan from a saved snapshot.

  atto-index agent-profile       Print the strict v1 catalog (not compliance).
  atto-index agent-validate ENTRIES_JSON   Validate extracted [agent] pairs.
  atto-index diagnostics list | explain CODE [BACKEND] | import DB < requests.jsonl | audit < requests.jsonl | history DB [CODE] [--backend NAME]
  atto-index agent-diagnostics REQUEST_JSON   Inspect declared compiler diagnostics.
  atto-index agent-return-clauses REQUEST_JSON|-   Inspect declared return-clause facts (bounded stdin with -).
  atto-index agent-edit-preview REQUEST_JSON   Preview a byte-bound repair.
  atto-index agent-edit-recheck REQUEST_JSON   Correlate declared compiler recheck.
  atto-index agent-edit-observation REQUEST_JSON   Correlate externally observed execution.
  atto-index agent-scalar-rewrite REQUEST_JSON   Correlate declared accepted scalar rewrite comparison.
  atto-index agent-scalar-runtime REQUEST_JSON   Correlate declared runtime witnesses.
  atto-index agent-scalar-call-footprint REQUEST_JSON   Correlate resolved scalar call footprint.
  atto-index agent-evidence STATIC_DB REQUEST_JSON [RUNTIME_DB]   Correlate declared evidence.
  atto-index error-flow query DB REQUEST.json\n  atto-index error-flow publish-path DB REQUEST.json PATH.tsv\n  atto-index error-flow publish DB UNIT PROFILE GENERATION PRIOR_GRAPH_OR_none SITES.tsv CALLS.tsv\n      Operator-local partial error inventory; no proof authority.\n  atto-index vector changes REPO_DIR PARENT CHILD PATH...
  atto-index vector declaration-changes REPO_DIR PARENT CHILD PATH BEFORE_FACTS AFTER_FACTS
  atto-index vector history PARENT embed DB REPO_ID REPO_DIR CHILD DIM PATH...
  Prefix read queries with vector history PARENT to query that profile.
  atto-index vector embed DB REPO_ID REPO_DIR COMMIT DIM PATH...
  atto-index vector facts embed DB REPO_ID REPO_DIR COMMIT DIM PATH FACTS.jsonl [PATH FACTS.jsonl ...]
  Prefix search, related, graph, edges and receipts with vector facts to query this profile.
  atto-index vector search DB REPO_ID COMMIT DIM QUERY K
  atto-index vector related DB REPO_ID COMMIT DIM KIND KEY K
  atto-index vector graph DB REPO_ID COMMIT DIM KIND KEY DEPTH LIMIT
  atto-index vector edges DB REPO_ID COMMIT DIM K
  atto-index pr dependency-receipt DB STATIC_ID STATIC_MANIFEST CONFIG FACTS DEP_MANIFEST\n  atto-index pr affected-sites STATIC_DB RUNTIME_DB REQUEST_JSON\n  atto-index pr analyze --repo DIR --base OID --head OID --attoc PATH --cache DIR [--resolution-commit OID] [--candidate-db NEW_FILE]\n  atto-index pr snapshot DB\n  atto-index pr --base REF --head REF [--repo DIR] [--attoc PATH]\n  atto-index pr --pr N [--remote NAME] [--repo DIR] [--attoc PATH]\n  atto-index pr delta A_DB B_DB H_DB A_ID B_ID H_ID\n  atto-index pr candidate A_DB B_DB H_DB M_DB A_ID B_ID H_ID M_ID\n  atto-index update [ROOT] [--db PATH] [--attoc PATH] [--jobs N] [--force] [--package-scopes]
  atto-index update [ROOT] --only-package NAME@VERSION [--only-namespace NAME] [--attoc PATH] [--jobs N] [--force]
      Produce a separate index of manifest entries and return its database path.

      Re-index only changed .atto units under ROOT (default .), delete removed ones.
  atto-index hist update [--repo DIR] [--db PATH] [--rev REF] [--max-commits N] [--max-merges N] [--generated PATTERN]...
  atto-index hist suspects PATH:LINE [--radius N] [--since REF] [--limit K] [--repo DIR] [--db PATH]
  atto-index hist seams PATH[:A-B] [--limit K] [--repo DIR] [--db PATH]
  atto-index hist facts [--attoc PATH] [--max-commits N] [--jobs N] [--repo DIR] [--db PATH]
  atto-index hist fn (UNIT::NAME/ARITY | NAME | PATH:LINE) [--limit K] [--repo DIR] [--db PATH]
  atto-index hist resolutions [--merge SHA] [--path PATH] [--outcome OUTCOME] [--limit K] [--repo DIR] [--db PATH]
  atto-index hist record-resolution [--repo DIR] [--db PATH]
  atto-index hist cochange (PATH | UNIT::NAME/ARITY) [--limit K] [--repo DIR] [--db PATH]
  atto-index hist labels [--rev REF] [--max-commits N] [--repo DIR]
  atto-index hist eval LABELS.json [--radius N] [--max-commits N] [--max-queries N] [--jobs N] [--repo DIR]
      Change history in .atto/index/history.sqlite: first-parent hunks, seams and
      carried anchors from git; with `hist facts`, the functions each commit
      changed; ranked suspect commits for a line.
  atto-index parity-declarations SOURCE LEFT.jsonl RIGHT.jsonl
  atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto
      Compare declared full position-free facts against exact source bytes.
  atto-index ingest FACTS.jsonl... [--db PATH] [--source FILE]
      Ingest atto-index-facts-v1 files produced by `attoc --index`.
  atto-index site-pins UNIT... [--db PATH]
      For a tool that binds probes to this index: its manifest, facts and
      compiler digests, and the source digest and statement sites of each UNIT.
  atto-index columnar export TABLE OUT [--db PATH]
      Export an allowlisted table (calls, functions, bindings, flows, guards,
      sites) to a checksummed ACOL columnar file. Derived; rebuild anytime.
  atto-index columnar scan FILE [COL=VALUE] [--columns a,b]
      Scan a columnar file, optionally filtering one column and projecting.
  atto-index serve --mcp [--db PATH] [--root DIR] [--auto-refresh] [--attoc PATH] [--attach NAME=DB] [--agent-history | --no-agent-log]
      Read-only MCP server on stdio. The local web console lists it while it runs.
      --agent-history keeps a record afterwards; --no-agent-log lists nothing.
  atto-index serve [--root DIR] [--db PATH] [--port PORT] [--attach runtime=DB] [--allow-control] [--attoc PATH]
      Local web console: the index, connected agents, MCP tools and queries.
      --allow-control lets it refresh the index and disconnect agents.\n  atto index aql AQL [--db PATH] [--attach runtime=DB]
  atto-index run [--root DIR] [--label TEXT] [--run-id ID] [--keep-text] [--keep-runs N] [--max-mb N] -- COMMAND [ARGS...]
      Run a program, pass its output through and record its log lines and spans
      against the source that printed them. Values are not stored.
  atto-index runs [RUN] | run-diff [BEFORE] [AFTER] | run-function FUNCTION [RUN]
      RUN is an ID, latest, last-good or last-failed.
  atto-index races [TARGET] | races ingest REPORT.json   [--root DIR] [--db PATH] [--max N]
      Races that `atto test --race` found; TARGET is an actor, Actor.field, file,
      file:LINE or class. `atto test` stores its own report when there is an index.
  atto-index <tool> [ARGS...] [--db PATH] [--json]
      Run one query and print JSON. Tools and their positional args:
        resolve TARGET | describe TARGET | refs TARGET | callers TARGET [DEPTH]
        callees TARGET [DEPTH] | paths TO [--from F] [--avoid F]... [--max N]
        escape OWNER ALLOCATION_ID BOUNDARY
        conditions FILE:LINE | related TARGET [up|down|both] | origin TARGET
        descendants TARGET | slice FILE:LINE [backward|forward] | effects TARGET
        actors [NAME] | impact TARGET | context TARGET [TASK] [MAX_TOKENS]
        similar QUERY [LIMIT] | vector-search QUERY [LIMIT]
        differential-slice MAP_ID LEFT_RUN RIGHT_RUN SITE_ID
        investigate-failure-auto MAP_ID RUN_ID
        coverage-slice MAP_ID RUN_ID SITE_ID | investigate-failure MAP_ID RUN_ID SITE_ID
        contract-inventory REQUEST_JSON
        contract-evidence MAP_ID SITE_ID TEST_ID CONTRACT_ID
        compare-runs MAP_ID LEFT_RUN RIGHT_RUN [AFTER]
        fault-localization MAP_ID | site-test-evidence MAP_ID SITE_ID [AFTER]
        search QUERY [text|regex|symbol|signature] | outline [PATH] | map [FOCUS]
        relations [RELATION TARGET [forward|reverse]] | locate TEXT | brief TASK
        about TARGET [--repo DIR]   (one declaration, with when it reached main)
        what-if TARGET remove|rename|signature|suspend|variant
        questions [sre|llm] | answer QUESTION [TARGET] [--max N] | which-log MESSAGE
        status [ROOT] | query SQL | aql QUERY
        vendored [ROOT]   (shared-stdlib copies pinned by vendor/atto-stdlib/lock.json)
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
        "--only-package",
        "--only-namespace",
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
        "--columns",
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
        && matches!(
            raw.get(1).map(String::as_str),
            Some("snapshot" | "delta" | "candidate" | "affected-sites" | "dependency-receipt")
        )
}

// Validate the execution-capable lane before any Git or compiler call.
fn validate_git_pr(raw: &[String]) -> Result<(), String> {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let mut args = raw.iter().skip(1);
    while let Some(flag) = args.next() {
        if !matches!(
            flag.as_str(),
            "--repo"
                | "--base"
                | "--head"
                | "--pr"
                | "--remote"
                | "--cache"
                | "--attoc"
                | "--runtime"
                | "--depth"
        ) || !seen.insert(flag.as_str())
        {
            return Err(format!("invalid or duplicate PR flag: {flag}"));
        }
        let value = args.next().ok_or("missing PR flag value")?;
        if value.is_empty() || value.starts_with('-') {
            return Err("empty or option-like PR flag value".into());
        }
        match flag.as_str() {
            "--base" | "--head" | "--remote" if !atto_index::pr::valid_ref(value) => {
                return Err("invalid Git ref or remote".into())
            }
            "--pr"
                if !value.bytes().all(|b| b.is_ascii_digit())
                    || value.parse::<u64>().ok().filter(|n| *n > 0).is_none() =>
            {
                return Err("invalid PR number".into())
            }
            "--depth"
                if value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=64).contains(n))
                    .is_none() =>
            {
                return Err("invalid PR depth".into())
            }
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

fn pinned_pr_mode(raw: &[String]) -> bool {
    raw.first().map(String::as_str) == Some("pr") && raw.get(1).map(String::as_str) == Some("analyze")
}

fn pinned_pr_options(raw: &[String]) -> Result<(atto_index::pr::PrOptions, Option<String>, Option<PathBuf>), String> {
    if !pinned_pr_mode(raw) { return Err("expected pr analyze".into()); }
    let mut flags=std::collections::BTreeMap::new();
    for pair in raw[2..].chunks(2) {
        if pair.len()!=2 || !matches!(pair[0].as_str(),"--repo"|"--base"|"--head"|"--attoc"|"--cache"|"--resolution-commit"|"--candidate-db")
            || pair[1].is_empty() || pair[1].starts_with('-') || flags.insert(pair[0].as_str(),pair[1].as_str()).is_some() {
            return Err("usage: atto-index pr analyze --repo DIR --base OID --head OID --attoc PATH --cache DIR [--resolution-commit OID] [--candidate-db NEW_FILE]".into());
        }
    }
    let get=|k:&str| flags.get(k).copied().ok_or_else(||format!("missing {k}"));
    let oid=|k:&str| -> Result<String,String> {
        let s=get(k)?;
        if !matches!(s.len(),40|64) || !s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
            || s.bytes().all(|b|b==b'0') { return Err("full lowercase Git object ID required".into()); }
        Ok(s.to_owned())
    };
    let base=oid("--base")?;
    let head=oid("--head")?;
    let resolution=if flags.contains_key("--resolution-commit") { Some(oid("--resolution-commit")?) } else { None };
    if base.len()!=head.len() || resolution.as_ref().is_some_and(|r|r.len()!=base.len()) {
        return Err("mixed Git object formats".into());
    }
    Ok((atto_index::pr::PrOptions{
        repo:PathBuf::from(get("--repo")?),base,head,
        attoc:PathBuf::from(get("--attoc")?),cache:PathBuf::from(get("--cache")?),
        runtime:None,impact_depth:3
    }, resolution, flags.get("--candidate-db").map(PathBuf::from)))
}

// Operator-local file I/O only; never called from MCP.
fn bounded_file(path: &str, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("input must be a regular file".into());
    }
    let mut bytes = Vec::new();
    file.take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(format!("input exceeds budget of {max} bytes"));
    }
    Ok(bytes)
}
fn bounded_text(path: &str, max: usize) -> Result<String, String> {
    String::from_utf8(bounded_file(path, max)?).map_err(|_| "input is not valid UTF-8".into())
}
fn bounded_error_file(path: &str, max: usize) -> Result<Vec<u8>, String> {
    bounded_file(path, max).map_err(|e| format!("error-flow input: {e}"))
}
fn error_flow_local(raw: &[String]) -> Result<Value, String> {
    use atto_index::{error_inventory_store, error_query};
    if raw
        .iter()
        .skip(1)
        .any(|a| a.is_empty() || a.starts_with('-'))
    {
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

// The stdio server's execution-capable options are operator policy.
// Validate the original tokens before the permissive general CLI parser.
fn validate_mcp_serve(raw: &[String]) -> Result<(), String> {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let mut aliases = HashSet::new();
    let mut args = raw.iter().skip(1);
    while let Some(flag) = args.next() {
        if flag != "--attach" && !seen.insert(flag.as_str()) {
            return Err(format!("duplicate MCP serve flag: {flag}"));
        }
        match flag.as_str() {
            "--mcp" | "--auto-refresh" | "--allow-pr" | "--agent-history" | "--no-agent-log" => {}
            "--db" | "--root" | "--attoc" | "--attach" => {
                let value = args.next().ok_or("missing MCP serve flag value")?;
                if value.is_empty() || value.starts_with('-') {
                    return Err("empty or option-like MCP serve flag value".into());
                }
                if flag == "--attach" {
                    let (alias, path) = value.split_once('=').ok_or("invalid MCP attachment")?;
                    if alias.is_empty() || path.is_empty() || !aliases.insert(alias) {
                        return Err("empty or duplicate MCP attachment".into());
                    }
                }
            }
            _ => return Err(format!("unsupported MCP serve flag: {flag}")),
        }
    }
    if !seen.contains("--mcp") {
        return Err("missing --mcp".into());
    }
    if (seen.contains("--auto-refresh") || seen.contains("--allow-pr"))
        && !seen.contains("--root")
    {
        return Err("MCP execution options require an explicit --root".into());
    }
    Ok(())
}

#[cfg(test)]
mod mcp_startup_policy_tests {
    use super::validate_mcp_serve;

    fn check(args: &[&str]) -> bool {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        validate_mcp_serve(&args).is_ok()
    }

    #[test]
    fn accepts_explicit_operator_configuration() {
        assert!(check(&["serve", "--mcp"]));
        assert!(check(&["serve", "--mcp", "--no-agent-log"]));
        assert!(check(&[
            "serve", "--mcp", "--root", ".", "--auto-refresh", "--allow-pr",
            "--agent-history", "--attoc", "/opt/atto/attoc", "--db", "index.sqlite",
            "--attach", "runtime=runtime.sqlite", "--attach", "proofs=proofs.sqlite",
        ]));
    }

    #[test]
    fn rejects_ambiguous_operator_configuration() {
        for args in [
            vec!["serve", "--mcp", "--root"],
            vec!["serve", "--mcp", "--db", ""],
            vec!["serve", "--mcp", "--db", "--root", "."],
            vec!["serve", "--mcp", "--auto-refresh"],
            vec!["serve", "--mcp", "--allow-pr"],
            vec!["serve", "--mcp", "--unknown"],
            vec!["serve", "--mcp", "--root", ".", "--root", "other"],
            vec!["serve", "--mcp", "--attach", "runtime"],
            vec!["serve", "--mcp", "--attach", "runtime="],
            vec!["serve", "--mcp", "--attach", "runtime=a", "--attach", "runtime=b"],
            vec!["serve", "--mcp", "extra"],
            vec!["serve", "--mcp", "--port", "7402"],
        ] {
            assert!(!check(&args), "{args:?}");
        }
    }
}

const HIST_USAGE: &str = "usage: atto-index hist update [--repo DIR] [--db PATH] [--rev REF] [--max-commits N] [--max-merges N] [--generated PATTERN]...\n       atto-index hist suspects PATH:LINE [--radius N] [--since REF] [--limit K] [--repo DIR] [--db PATH]\n       atto-index hist seams PATH[:A-B] [--limit K] [--repo DIR] [--db PATH]\n       atto-index hist facts [--attoc PATH] [--max-commits N] [--jobs N] [--repo DIR] [--db PATH]\n       atto-index hist fn (UNIT::NAME/ARITY | NAME | PATH:LINE) [--limit K] [--repo DIR] [--db PATH]\n       atto-index hist resolutions [--merge SHA] [--path PATH] [--outcome OUTCOME] [--limit K] [--repo DIR] [--db PATH]\n       atto-index hist record-resolution [--repo DIR] [--db PATH]\n       atto-index hist cochange (PATH | UNIT::NAME/ARITY) [--limit K] [--repo DIR] [--db PATH]\n       atto-index hist labels [--rev REF] [--max-commits N] [--repo DIR]\n       atto-index hist eval LABELS.json [--radius N] [--max-commits N] [--max-queries N] [--jobs N] [--repo DIR]";

type HistFlags = std::collections::BTreeMap<String, Vec<String>>;

/// Strict parser for `hist`: one positional at most, known flags only, each
/// with a value that is not option-like, no duplicates except `--generated`.
fn hist_flags(raw: &[String], allowed: &[&str]) -> Result<(Vec<String>, HistFlags), String> {
    let mut pos = Vec::new();
    let mut flags: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut it = raw.iter().skip(2);
    while let Some(a) = it.next() {
        if a.starts_with('-') {
            if !allowed.contains(&a.as_str()) {
                return Err(format!("unsupported hist flag {a}\n{HIST_USAGE}"));
            }
            let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
            if v.is_empty() || v.starts_with('-') {
                return Err(format!("empty or option-like value for {a}"));
            }
            let entry = flags.entry(a.clone()).or_default();
            if !entry.is_empty() && a != "--generated" {
                return Err(format!("duplicate hist flag {a}"));
            }
            entry.push(v.clone());
        } else {
            pos.push(a.clone());
        }
    }
    Ok((pos, flags))
}

fn hist_number<T: std::str::FromStr + PartialOrd>(
    flags: &std::collections::BTreeMap<String, Vec<String>>,
    name: &str,
    default: T,
    max: T,
) -> Result<T, String> {
    match flags.get(name).and_then(|v| v.first()) {
        None => Ok(default),
        Some(v) => v
            .parse::<T>()
            .ok()
            .filter(|n| *n <= max)
            .ok_or_else(|| format!("{name} must be a nonnegative integer within bounds")),
    }
}

fn hist_local(raw: &[String]) -> Result<Value, String> {
    use atto_index::{history, history_cochange, history_eval, history_fn, history_merge};
    let sub = raw.get(1).map(String::as_str).unwrap_or("");
    let allowed: &[&str] = match sub {
        "update" => &["--repo", "--db", "--rev", "--max-commits", "--max-merges", "--generated"],
        "suspects" => &["--repo", "--db", "--radius", "--since", "--limit"],
        "seams" | "fn" | "cochange" => &["--repo", "--db", "--limit"],
        "facts" => &["--repo", "--db", "--attoc", "--max-commits", "--jobs"],
        "resolutions" => &["--repo", "--db", "--merge", "--path", "--outcome", "--limit"],
        "record-resolution" => &["--repo", "--db"],
        "labels" => &["--repo", "--rev", "--max-commits"],
        "eval" => &["--repo", "--radius", "--max-commits", "--max-queries", "--jobs"],
        _ => return Err(HIST_USAGE.into()),
    };
    let (pos, flags) = hist_flags(raw, allowed)?;
    let one = |k: &str| flags.get(k).and_then(|v| v.first()).cloned();
    let repo = PathBuf::from(one("--repo").unwrap_or_else(|| ".".into()));
    let db = one("--db")
        .map(PathBuf::from)
        .unwrap_or_else(|| history::default_db(&repo));
    match sub {
        "update" => {
            if !pos.is_empty() {
                return Err(HIST_USAGE.into());
            }
            history::update(&history::UpdateOptions {
                repo,
                db,
                rev: one("--rev").unwrap_or_else(|| "HEAD".into()),
                max_commits: hist_number(
                    &flags,
                    "--max-commits",
                    history::DEFAULT_MAX_COMMITS,
                    history::MAX_COMMITS_LIMIT,
                )?,
                generated: flags.get("--generated").cloned().unwrap_or_default(),
                max_merges: hist_number(
                    &flags,
                    "--max-merges",
                    history_merge::DEFAULT_MAX_MERGES,
                    history::MAX_COMMITS_LIMIT,
                )?,
            })
        }
        "facts" => {
            if !pos.is_empty() {
                return Err(HIST_USAGE.into());
            }
            let jobs = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
            history_fn::backfill(&history_fn::FactsOptions {
                repo,
                db,
                attoc: one("--attoc").map_or_else(update::default_attoc, PathBuf::from),
                max_commits: hist_number(
                    &flags,
                    "--max-commits",
                    history_fn::DEFAULT_MAX_COMMITS,
                    history::MAX_COMMITS_LIMIT,
                )?,
                jobs: hist_number(&flags, "--jobs", jobs.min(update::MAX_JOBS), update::MAX_JOBS)?,
            })
        }
        "fn" => {
            let [spec] = pos.as_slice() else {
                return Err(HIST_USAGE.into());
            };
            history_fn::fn_in_repo(
                &repo,
                &db,
                spec,
                hist_number(
                    &flags,
                    "--limit",
                    history_fn::DEFAULT_FN_LIMIT,
                    history_fn::MAX_FN_LIMIT,
                )?,
            )
        }
        "cochange" => {
            let [item] = pos.as_slice() else {
                return Err(HIST_USAGE.into());
            };
            history_cochange::cochange_in_repo(
                &repo,
                &db,
                item,
                hist_number(
                    &flags,
                    "--limit",
                    history_cochange::DEFAULT_LIMIT,
                    history_cochange::MAX_LIMIT,
                )?,
            )
        }
        "labels" => {
            if !pos.is_empty() {
                return Err(HIST_USAGE.into());
            }
            history_eval::labels(
                &repo,
                &one("--rev").unwrap_or_else(|| "HEAD".into()),
                hist_number(
                    &flags,
                    "--max-commits",
                    history::DEFAULT_MAX_COMMITS,
                    history::MAX_COMMITS_LIMIT,
                )?,
            )
        }
        "eval" => {
            let [labels] = pos.as_slice() else {
                return Err(HIST_USAGE.into());
            };
            let jobs = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
            history_eval::evaluate(&history_eval::EvalOptions {
                repo,
                labels: PathBuf::from(labels),
                radius: hist_number(&flags, "--radius", history::DEFAULT_RADIUS, history::MAX_RADIUS)?,
                max_commits: hist_number(
                    &flags,
                    "--max-commits",
                    history::DEFAULT_MAX_COMMITS,
                    history::MAX_COMMITS_LIMIT,
                )?,
                max_queries: hist_number(
                    &flags,
                    "--max-queries",
                    history_eval::DEFAULT_MAX_QUERIES,
                    history_eval::MAX_QUERIES,
                )?,
                jobs: hist_number(&flags, "--jobs", jobs.min(update::MAX_JOBS), update::MAX_JOBS)?,
            })
        }
        "resolutions" | "record-resolution" if !pos.is_empty() => Err(HIST_USAGE.into()),
        "record-resolution" => history_merge::record_resolution(&repo, &db),
        "resolutions" => history_merge::resolutions_in_repo(
            &repo,
            &db,
            &history_merge::ResolutionsQuery {
                merge: one("--merge").as_deref(),
                path: one("--path").as_deref(),
                outcome: one("--outcome").as_deref(),
                limit: hist_number(
                    &flags,
                    "--limit",
                    history_merge::DEFAULT_LIMIT,
                    history_merge::MAX_LIMIT,
                )?,
            },
        ),
        "suspects" => {
            let [loc] = pos.as_slice() else {
                return Err(HIST_USAGE.into());
            };
            history::suspects_in_repo(&history::SuspectsRequest {
                repo: &repo,
                db: &db,
                loc,
                radius: hist_number(
                    &flags,
                    "--radius",
                    history::DEFAULT_RADIUS,
                    history::MAX_RADIUS,
                )?,
                limit: hist_number(
                    &flags,
                    "--limit",
                    history::DEFAULT_SUSPECTS_LIMIT,
                    history::MAX_SUSPECTS_LIMIT,
                )?,
                since: one("--since").as_deref(),
            })
        }
        _ => {
            let [spec] = pos.as_slice() else {
                return Err(HIST_USAGE.into());
            };
            history::seams_in_repo(
                &repo,
                &db,
                spec,
                hist_number(
                    &flags,
                    "--limit",
                    history::DEFAULT_SEAMS_LIMIT,
                    history::MAX_SEAMS_LIMIT,
                )?,
            )
        }
    }
}

/// `columnar export TABLE OUT [--db PATH]` / `columnar scan FILE [COL=VALUE] [--columns a,b]`.
/// Export reads a read-only store; scan reads only the columnar file.
fn columnar_local(raw: &[String]) -> Result<Value, String> {
    use atto_index::columnar::{self, Cell};
    match raw.get(1).map(String::as_str) {
        Some("export") if raw.len() == 4 || raw.len() == 6 => {
            let table = &raw[2];
            let out = &raw[3];
            let db = if raw.len() == 6 {
                if raw[4] != "--db" {
                    return Err("usage: atto-index columnar export TABLE OUT [--db PATH]".into());
                }
                PathBuf::from(&raw[5])
            } else {
                update::default_db(std::path::Path::new("."))
            };
            if !db.is_file() {
                return Err(format!("{}: no index (run `atto-index update <root>` first)", db.display()));
            }
            let store = Store::open_readonly(&db)?;
            let bytes = columnar::export_table(&store.conn, table)?;
            std::fs::write(out, &bytes).map_err(|e| e.to_string())?;
            Ok(json!({"table": table, "bytes": bytes.len(), "output": out}))
        }
        Some("scan") if raw.len() >= 3 => {
            let bytes = bounded_file(&raw[2], columnar::MAX_FILE_BYTES)?;
            let file = columnar::ColumnarFile::parse(&bytes)?;
            let mut filter = None;
            let mut projection: Option<Vec<&str>> = None;
            let mut i = 3;
            while i < raw.len() {
                if raw[i] == "--columns" {
                    let spec = raw.get(i + 1).ok_or("missing --columns value")?;
                    projection = Some(spec.split(',').collect());
                    i += 2;
                } else if let Some((col, val)) = raw[i].split_once('=') {
                    if col.is_empty() || val.is_empty() || filter.is_some() {
                        return Err("scan takes at most one COL=VALUE filter".into());
                    }
                    filter = Some((col.to_string(), val.to_string()));
                    i += 1;
                } else {
                    return Err("usage: atto-index columnar scan FILE [COL=VALUE] [--columns a,b]".into());
                }
            }
            let filter_cell = filter.as_ref().map(|(col, val)| -> Result<_, String> {
                let ty = file.columns.iter().find(|c| &c.name == col)
                    .ok_or_else(|| format!("unknown filter column {col}"))?.ty;
                Ok((col.clone(), match ty {
                    columnar::ColType::DictString => Cell::Str(val.clone()),
                    columnar::ColType::I64 => Cell::Int(val.parse().map_err(|_| format!("invalid integer filter value {val}"))?),
                    columnar::ColType::F32 => Cell::Float(val.parse().map_err(|_| format!("invalid float filter value {val}"))?),
                }))
            }).transpose()?;
            let rows = file.scan(
                filter_cell.as_ref().map(|(c, v)| (c.as_str(), v)),
                projection.as_deref(),
            )?;
            Ok(json!({"rows": rows, "count": rows.len()}))
        }
        _ => Err("usage: atto-index columnar export TABLE OUT [--db PATH] | atto-index columnar scan FILE [COL=VALUE] [--columns a,b]".into()),
    }
}

fn run() -> Result<Value, String> {
    // A recorded command may have arguments that are not UTF-8.
    if std::env::args_os().nth(1).is_some_and(|a| a == "run") {
        return run_cli::run(std::env::args_os().skip(2).collect());
    }
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str) == Some("scalar-impact") { return atto_index::scalar_impact::run(&raw[1..]); }
    if matches!(raw.first().map(String::as_str), Some("runs" | "run-diff" | "run-function")) {
        return run_cli::ask(&raw);
    }
    if raw.first().map(String::as_str) == Some("races") { return run_cli::races(&raw[1..]); }
    if raw.first().map(String::as_str) == Some("vector") { return vector_cli::run(&raw[1..]); }
    if matches!(raw.first().map(String::as_str), Some("diagnostics"|"errors-at"|"error")) {
        let request = match raw[0].as_str() {
            "diagnostics" if raw.len()==3 => serde_json::from_slice(&bounded_file(&raw[2],65536)?)
                .map_err(|e|e.to_string())?,
            "errors-at" if raw.len()==4 => json!({"unit":raw[2],"line":raw[3].parse::<u32>().map_err(|_|"invalid line")?}),
            "error" if raw.len()==3 => json!({"code":raw[2]}),
            _ => return Err("expected diagnostics DB REQUEST.json | errors-at DB UNIT LINE | error DB CODE".into())
        };
        atto_index::diagnostics::admit(&request)?;
        let store=Store::open_readonly(std::path::Path::new(&raw[1]))?;
        return mcp::call_tool(&store,None,atto_index::diagnostics::TOOL,&request);
    }
    if raw.first().map(String::as_str) == Some("serve")
        && raw.iter().any(|arg| arg == "--mcp")
    {
        validate_mcp_serve(&raw)?;
    }
    if raw.first().map(String::as_str) == Some("error-flow") {
        return error_flow_local(&raw);
    }

    if pinned_pr_mode(&raw) {
        let (opts, resolution, destination) = pinned_pr_options(&raw)?;
        return atto_index::pr::analyze_pinned_to_db(&opts, resolution.as_deref(), destination.as_deref());
    }
    // Reserved local subcommands never fall through to Git/attoc execution.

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
    if raw.first().map(String::as_str) == Some("diagnostics") {
        return atto_index::diagnostic_bank::command(&raw[1..]);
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
        if raw
            .iter()
            .skip(2)
            .any(|v| v.is_empty() || v.starts_with('-'))
        {
            return Err("invalid positional PR evidence argument".into());
        }
        return match raw.get(1).map(String::as_str) {
            Some("dependency-receipt") if raw.len()==8 => {
                let store=Store::open_readonly(std::path::Path::new(&raw[2]))?;
                atto_index::dependency_store::pr_dependency_receipt(&store,[&raw[3],&raw[4],&raw[5],&raw[6],&raw[7]])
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
            _=>Err("usage: atto-index pr dependency-receipt DB STATIC_ID STATIC_MANIFEST CONFIG FACTS DEP_MANIFEST | pr snapshot DB | pr delta A_DB B_DB H_DB A_ID B_ID H_ID | pr candidate A_DB B_DB H_DB M_DB A_ID B_ID H_ID M_ID".into())
        };
    }
    if raw.first().map(String::as_str) == Some("columnar") {
        return columnar_local(&raw);
    }
    if raw.first().map(String::as_str) == Some("hist") {
        return hist_local(&raw);
    }
    if raw.first().map(String::as_str) == Some("pr") {
        validate_git_pr(&raw)?;
    }
    let targeted = raw.iter().any(|v| v.starts_with("--only-"));
    let a = parse(raw);
    if targeted && (a.pos.first().map(String::as_str) != Some("update") || a.pos.len() > 2
        || !a.has("--only-package")
        || a.flags.iter().any(|(k,v)| match k.as_str() {
            "--only-package" | "--only-namespace" | "--attoc" | "--jobs" | "--compiler-git-sha" =>
                v.as_deref().is_none_or(|s| s.is_empty() || s.starts_with("--")) || a.all(k).len() != 1,
            "--force" | "--package-scopes" => false,
            _ => true,
        })) {
        return Err("targeted update requires one --only-package NAME@VERSION, optional --only-namespace NAME and an automatically selected database".into());
    }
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
            let jobs = match a.get("--jobs") {
                Some(v) => v
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=update::MAX_JOBS).contains(n))
                    .ok_or_else(|| {
                        format!("--jobs must be an integer in 1..={}", update::MAX_JOBS)
                    })?,
                None => update::default_jobs(),
            };
            let options = update::UpdateOptions {
                root,
                attoc: a
                    .get("--attoc")
                    .map(PathBuf::from)
                    .unwrap_or_else(update::default_attoc),
                jobs,
                force: a.has("--force"),
                compiler_git_sha: a.get("--compiler-git-sha").map(str::to_string),
            };
            if targeted {
                return update::update_selected(&options,
                    a.get("--only-package").ok_or("--only-namespace requires --only-package")?,
                    a.get("--only-namespace"));
            }
            let mut store = Store::open(&db_for(&options.root))?;
            update::update_with_scopes(&mut store, &options, a.has("--package-scopes"))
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
                return Err(
                    "usage: atto-index parity-declarations SOURCE LEFT.jsonl RIGHT.jsonl".into(),
                );
            }
            let source = bounded_file(&need(1, "SOURCE")?, 16 * 1024 * 1024)?;
            let l = bounded_text(&need(2, "LEFT.jsonl")?, 64 * 1024 * 1024)?;
            let r = bounded_text(&need(3, "RIGHT.jsonl")?, 64 * 1024 * 1024)?;
            let v = atto_index::parity::compare_declarations(&source, &l, &r)?;
            if v["equal"] != true {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                return Err("declaration facts differ".into());
            }
            Ok(v)
        }
        "parity-source" => {
            if a.pos.len() != 4 || !a.flags.is_empty() {
                return Err(
                    "usage: atto-index parity-source LEFT.jsonl RIGHT.jsonl SOURCE.atto".into(),
                );
            }
            let l = bounded_text(&need(1, "LEFT.jsonl")?, 64 * 1024 * 1024)?;
            let r = bounded_text(&need(2, "RIGHT.jsonl")?, 64 * 1024 * 1024)?;
            let src = bounded_file(&need(3, "SOURCE.atto")?, 16 * 1024 * 1024)?;
            let v = atto_index::parity::compare_source_bound(&l, &r, &src)?;
            if v["source_bound_profile_match"] != true {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                return Err("source-bound parity profile mismatch".into());
            }
            Ok(v)
        }
        "parity" => {
            let l = bounded_text(&need(1, "LEFT.jsonl")?, 64 * 1024 * 1024)?;
            let r = bounded_text(&need(2, "RIGHT.jsonl")?, 64 * 1024 * 1024)?;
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
                    .map(|p| bounded_text(p, 16 * 1024 * 1024))
                    .transpose()?;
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
                if a.pos.len() != 1 {
                    return Err("unexpected serve argument".into());
                }
                let mut seen = std::collections::HashSet::new();
                for (flag, value) in &a.flags {
                    let boolean = flag == "--allow-control";
                    if !(boolean || matches!(flag.as_str(), "--db" | "--root" | "--port" | "--attach" | "--attoc"))
                        || value.is_none() != boolean
                        || (flag != "--attach" && !seen.insert(flag))
                    {
                        return Err(format!("unsupported or duplicate web flag {flag}"));
                    }
                }
                let root = PathBuf::from(a.get("--root").unwrap_or("."));
                let db = db_for(&root);
                let mut attach = Vec::new();
                for spec in a.all("--attach") {
                    let (alias, path) = spec.split_once('=').ok_or("invalid --attach")?;
                    attach.push((alias.to_string(), PathBuf::from(path)));
                }
                let port = a
                    .get("--port")
                    .unwrap_or("7402")
                    .parse::<u16>()
                    .map_err(|_| "invalid port")?;
                let console = Console::new(console::Options {
                    // Another folder's database says nothing about this folder.
                    root: (a.has("--root") || !a.has("--db")).then_some(root),
                    attoc: a.get("--attoc").map(PathBuf::from).unwrap_or_else(update::default_attoc),
                    allow_control: a.has("--allow-control"),
                    db,
                    attach,
                })?;
                local_web::serve(port, "AttoIndex", console)?;
                return Ok(Value::Null);
            }
            let mut seen = std::collections::HashSet::new();
            if a.pos.len() != 1 {
                return Err("unexpected serve argument".into());
            }
            for (flag, value) in &a.flags {
                let boolean = matches!(flag.as_str(), "--mcp" | "--auto-refresh" | "--allow-pr" | "--agent-history" | "--no-agent-log");
                let valued = matches!(flag.as_str(), "--db" | "--root" | "--attoc" | "--attach");
                if boolean {
                    if value.is_some() || !seen.insert(flag.as_str()) {
                        return Err(format!("unsupported or duplicate MCP flag {flag}"));
                    }
                } else if valued {
                    if value.is_none() || (flag != "--attach" && !seen.insert(flag.as_str())) {
                        return Err(format!("unsupported or duplicate MCP flag {flag}"));
                    }
                } else {
                    return Err(format!("unsupported MCP flag {flag}"));
                }
            }
            let root = a.get("--root").map(PathBuf::from);
            let db = a.get("--db").map(PathBuf::from).unwrap_or_else(|| {
                update::default_db(root.as_deref().unwrap_or(std::path::Path::new(".")))
            });
            let mut attach = Vec::new();
            for spec in a.all("--attach") {
                let (name, path) = spec
                    .split_once('=')
                    .filter(|(n, p)| !n.is_empty() && !p.is_empty())
                    .ok_or("invalid --attach (expected NAME=DB)")?;
                attach.push((name.to_string(), PathBuf::from(path)));
            }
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
                agent_log: match (a.has("--agent-history"), a.has("--no-agent-log")) {
                    (true, true) => return Err("--agent-history and --no-agent-log exclude each other".into()),
                    (true, false) => AgentLog::History,
                    (false, true) => AgentLog::Off,
                    (false, false) => AgentLog::Live,
                },
            })?;
            Ok(Value::Null)
        }
        "vendored" => {
            // Works before the first `update`: with no index every unit reports UNINDEXED.
            let root = PathBuf::from(p(1).unwrap_or_else(|| ".".into()));
            let db = db_for(&root);
            let store = if db.exists() {
                Store::open_readonly(&db)?
            } else {
                Store::open_memory()?
            };
            atto_index::vendored::report(&store, &root)
        }
        tool => {
            let db_root = if tool == "status" {
                p(1).map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
            } else {
                PathBuf::from(".")
            };
            let store = Store::open_readonly(&db_for(&db_root))?;
            for spec in a.all("--attach") {
                let (alias, path) = spec
                    .split_once('=')
                    .filter(|(n, p)| !n.is_empty() && !p.is_empty())
                    .ok_or("invalid --attach (expected NAME=DB)")?;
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
                "search" => ("atto_index_search", json!({"query": need(1, "QUERY")?, "mode": p(2).unwrap_or_else(|| "text".into())})),
                "outline" => ("atto_index_outline", json!({"path": p(1)})),
                "map" => ("atto_index_map", json!({"focus": p(1)})),
                "relations" => (
                    "atto_index_relations",
                    json!({"relation": p(1), "target": p(2), "direction": p(3).unwrap_or_else(|| "reverse".into())}),
                ),
                "locate" => ("atto_index_locate", json!({"text": need(1, "TEXT")?})),
                "brief" => ("atto_index_brief", json!({"task": need(1, "TASK")?})),
                "about" => {
                    let target = need(1, "TARGET")?;
                    let mut reply = mcp::call_tool(&store, None, "atto_index_about", &json!({"target": target}))?;
                    let id = atto_index::code_map::identity(&atto_index::query::Index::new(&store.conn), &target)?;
                    let repo = PathBuf::from(a.get("--repo").unwrap_or("."));
                    atto_index::introduced::attach(&repo, &mut reply, &id);
                    return Ok(reply);
                }
                "what-if" => ("atto_index_what_if", json!({"target": need(1, "TARGET")?, "change": need(2, "CHANGE")?})),
                "questions" => (
                    "atto_index_questions",
                    p(1).map_or_else(|| json!({}), |a| json!({"audience": a})),
                ),
                "answer" => {
                    let mut args = json!({"question": need(1, "QUESTION")?,
                        "limit": a.get("--max").and_then(|m| m.parse::<u64>().ok()).unwrap_or(50)});
                    if let Some(target) = p(2) {
                        args["target"] = json!(target);
                    }
                    ("atto_index_answer", args)
                }
                "which-log" => ("atto_index_match_log", json!({"message": need(1, "MESSAGE")?})),
                "actors" => ("atto_index_actors", json!({"name": p(1)})),
                "impact" => ("atto_index_impact", json!({"target": need(1, "TARGET")?})),
                "context" => (
                    "atto_index_context",
                    json!({"target": need(1, "TARGET")?, "task": p(2).unwrap_or_else(|| "general".into()),
                    "max_tokens": p(3).and_then(|m| m.parse::<u64>().ok()).unwrap_or(6000)}),
                ),
                "escape" => (
                    "atto_index_escape_explain",
                    json!({"owner":need(1,"OWNER")?,"allocation_id":need(2,"ALLOCATION_ID")?,"boundary":need(3,"BOUNDARY")?}),
                ),
                "differential-slice" => ("atto_index_differential_slice",json!({"map_id":need(1,"MAP_ID")?,"left_run":need(2,"LEFT_RUN")?,"right_run":need(3,"RIGHT_RUN")?,"semantic_id":need(4,"SITE_ID")?})),
                "investigate-failure-auto" => ("atto_index_investigate_failure_auto",json!({"map_id":need(1,"MAP_ID")?,"run_id":need(2,"RUN_ID")?})),
                "coverage-slice" | "investigate-failure" => (
                    if cmd=="coverage-slice" {"atto_index_coverage_slice"} else {"atto_index_investigate_failure"},
                    json!({"map_id":need(1,"MAP_ID")?,"run_id":need(2,"RUN_ID")?,"semantic_id":need(3,"SITE_ID")?})),
                "contract-inventory" => {
                    use std::io::Read;
                    let mut bytes=Vec::new();
                    std::fs::File::open(need(1,"REQUEST_JSON")?).map_err(|e|e.to_string())?
                        .take(262145).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
                    if bytes.len()>262144{return Err("contract inventory input exceeds byte budget".into());}
                    let request:Value=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
                    return mcp::call_tool(&store,None,"atto_index_contract_inventory",&request);
                }
                "contract-evidence" => ("atto_index_contract_evidence",json!({"map_id":need(1,"MAP_ID")?,"semantic_id":need(2,"SITE_ID")?,"test_id":need(3,"TEST_ID")?,"contract_id":need(4,"CONTRACT_ID")?})),
                "compare-runs" => ("atto_index_compare_runs",json!({"map_id":need(1,"MAP_ID")?,"left_run":need(2,"LEFT_RUN")?,"right_run":need(3,"RIGHT_RUN")?,"after":p(4).map(|v|v.parse::<i64>()).transpose().map_err(|e|e.to_string())?.unwrap_or(-1)})),
                "fault-localization" => ("atto_index_fault_localization",json!({"map_id":need(1,"MAP_ID")?})),
                "site-test-evidence" => ("atto_index_site_test_evidence",json!({"map_id":need(1,"MAP_ID")?,"semantic_id":need(2,"SITE_ID")?,"after":p(3).unwrap_or_default()})),
                "site-pins" => {
                    let units: Vec<&str> = a.pos.iter().skip(1).map(String::as_str).collect();
                    return atto_index::dependency_store::site_pins(&store, &units);
                }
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
                "aql" => {
                    return mcp::call_tool(
                        &store,
                        None,
                        "execute_aql",
                        &json!({"query":need(1,"QUERY")?}),
                    );
                }
                "aql-preview" => return atto_index::web_queries::query(&store, &need(1, "AQL")?),
                "similar" => (
                    "atto_index_similar",
                    json!({"query": need(1, "QUERY")?, "limit": p(2).and_then(|d| d.parse::<u64>().ok()).unwrap_or(10)}),
                ),
                "vector-search" => {
                    return atto_index::vector::similar(
                        &store.conn,
                        &need(1, "QUERY")?,
                        p(2).and_then(|d| d.parse::<usize>().ok()).unwrap_or(10),
                    )
                }
                "query" | "sql" => {
                    // Operator-local escape hatch, but still under the same
                    // cooperative query budget as typed AQL.
                    let q = need(1, "SQL")?;
                    return store.with_query_budget(|| {
                        atto_index::query::Index::new(&store.conn).sql(&q, 200)
                    });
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
    let mut gh = std::process::Command::new("gh");
    gh.current_dir(repo).args([
        "pr",
        "view",
        n,
        "--json",
        "baseRefName",
        "-q",
        ".baseRefName",
    ]);
    let out = atto_index::process::run_bounded(
        &mut gh,
        std::time::Duration::from_secs(60),
        Some(64 * 1024),
        64 * 1024,
    )
    .map_err(|e| format!("gh: {e}"))?;
    let base = out
        .stdout_string()
        .map_err(|e| format!("gh: {e}"))?
        .trim()
        .to_string();
    if out.code != Some(0) || !atto_index::pr::valid_ref(&base) {
        return Err(format!("gh pr view {n} failed: {}", out.stderr_lossy()));
    }
    let head_ref = format!("refs/atto-index/pr/{n}");
    let base_ref = format!("refs/atto-index/pr/{n}-base");
    let mut fetch = std::process::Command::new("git");
    fetch.arg("-C").arg(repo).args([
        "fetch",
        "-q",
        remote,
        &format!("+pull/{n}/head:{head_ref}"),
        &format!("+refs/heads/{base}:{base_ref}"),
    ]);
    let out = atto_index::process::run_bounded(
        &mut fetch,
        atto_index::process::GIT_TIMEOUT,
        None,
        64 * 1024,
    )
    .map_err(|e| format!("git fetch: {e}"))?;
    if out.code != Some(0) {
        let detail = out.stderr_lossy();
        return Err(if detail.is_empty() {
            format!("git fetch of PR {n} failed")
        } else {
            format!("git fetch of PR {n} failed: {detail}")
        });
    }
    Ok((base_ref, head_ref))
}

#[cfg(test)]
mod pr_dispatch_tests {
    use super::*;
    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|v| v.to_string()).collect()
    }
    #[test]
    fn reserved_evidence_commands_never_select_git_lane() {
        for cmd in ["snapshot", "delta", "candidate", "dependency-receipt"] {
            for suffix in [
                vec![],
                vec!["--pr", "42"],
                vec!["db"],
                vec!["--base", "main", "--head", "feature"],
            ] {
                let mut a = vec!["pr", cmd];
                a.extend(suffix);
                assert!(local_pr_mode(&args(&a)));
                assert!(validate_git_pr(&args(&a)).is_err());
            }
        }
    }
    #[test]
    fn git_pr_admission_is_exclusive_and_strict() {
        let flags = [
            ("--pr", "42"),
            ("--base", "main"),
            ("--head", "feature"),
            ("--remote", "origin"),
        ];
        for mask in 0..16 {
            let mut a = vec!["pr"];
            for (i, (k, v)) in flags.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    a.extend([*k, *v]);
                }
            }
            let expected = matches!(mask, 1 | 6 | 9);
            assert_eq!(validate_git_pr(&args(&a)).is_ok(), expected, "{a:?}");
            assert!(!local_pr_mode(&args(&a)));
        }
        for bad in [
            vec!["pr", "--pr", "0"],
            vec!["pr", "--pr", "-1"],
            vec!["pr", "--pr", "42", "--pr", "43"],
            vec!["pr", "--pr", "42", "--unknown", "x"],
            vec!["pr", "--pr", "42", "--repo"],
            vec!["pr", "--base", "main", "--head", "--pr"],
            vec!["pr", "--pr", "42", "--depth", "no"],
            vec!["pr", "--pr", "42", "--depth", "0"],
            vec!["pr", "--pr", "42", "--depth", "65"],
            vec!["pr", "--pr", "42", "surprise"],
        ] {
            assert!(validate_git_pr(&args(&bad)).is_err(), "{bad:?}");
        }
        assert!(validate_git_pr(&args(&["pr", "--pr", "42", "--depth", "64"])).is_ok());
    }
}

#[cfg(test)]
mod pinned_pr_tests {
    use super::*;
    #[test]
    fn pinned_lane_is_reachable_and_exclusive() {
        let a="a".repeat(40); let b="b".repeat(40); let c="c".repeat(40);
        let raw:Vec<String>=["pr","analyze","--repo",".","--base",&a,"--head",&b,
            "--attoc","attoc","--cache","cache","--resolution-commit",&c].iter().map(|s|s.to_string()).collect();
        assert!(pinned_pr_mode(&raw));
        assert!(!local_pr_mode(&raw));
        assert!(validate_git_pr(&raw).is_err());
        let (opts,r,dest)=pinned_pr_options(&raw).unwrap();
        assert!(dest.is_none());
        let mut with_db=raw.clone();with_db.extend(["--candidate-db".into(),"candidate.sqlite".into()]);
        assert_eq!(pinned_pr_options(&with_db).unwrap().2,Some(PathBuf::from("candidate.sqlite")));
        assert_eq!(opts.base,a); assert_eq!(opts.head,b); assert_eq!(r,Some(c));
        let mut duplicate=raw.clone(); duplicate.extend(["--base".into(),"main".into()]);
        assert!(pinned_pr_options(&duplicate).is_err());
        let mut wrong=raw.clone(); wrong[13]="HEAD".into();
        assert!(pinned_pr_options(&wrong).is_err());
        let mut mixed=raw.clone(); mixed[13]="d".repeat(64);
        assert!(pinned_pr_options(&mixed).is_err());
    }
}
