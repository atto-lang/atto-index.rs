//! `atto-index run` and the queries over recorded runs.

use std::ffi::OsString;
use std::path::PathBuf;

use atto_index::runs::{capture, path_beside, query};
use atto_index::update;
use serde_json::{json, Value};

const RUN: &str = "usage: atto-index run [--root DIR] [--db PATH] [--label TEXT] [--run-id ID] [--keep-text] [--keep-runs N] [--max-mb N] -- COMMAND [ARGS...]";
const QUERY: &str = "usage: atto-index runs [RUN] | run-diff [BEFORE] [AFTER] | run-function FUNCTION [RUN]   [--root DIR] [--db PATH] [--max N]";

/// Exits as the command does, or with 125 when recording could not begin and
/// the command never ran. `args` starts after the word `run`.
pub fn run(args: Vec<OsString>) -> Result<Value, String> {
    let split = args.iter().position(|a| a == "--").ok_or(RUN)?;
    let command = &args[split + 1..];
    if command.is_empty() {
        return Err(RUN.into());
    }
    let mut root = PathBuf::from(".");
    let (mut db, mut run_id, mut label, mut keep_text) = (None, None, None, false);
    let (mut keep_runs, mut max_mb) = (50i64, 200i64);
    let mut flags = args[..split].iter().map(|a| a.to_str().ok_or(RUN));
    while let Some(flag) = flags.next() {
        let flag = flag?;
        if flag == "--keep-text" {
            keep_text = true;
            continue;
        }
        let value = flags.next().ok_or(RUN)??;
        let number = || value.parse::<i64>().ok().filter(|n| (1..=1_000_000).contains(n)).ok_or(RUN);
        match flag {
            "--root" => root = PathBuf::from(value),
            "--db" => db = Some(PathBuf::from(value)),
            "--run-id" => run_id = Some(value.to_string()),
            "--label" => label = Some(value.to_string()),
            "--keep-runs" => keep_runs = number()?,
            "--max-mb" => max_mb = number()?,
            _ => return Err(RUN.into()),
        }
    }
    let static_db = db.unwrap_or_else(|| update::default_db(&root));
    let options = capture::Options { root, runs_db: path_beside(&static_db), static_db, run_id, label, keep_text, keep_runs,
        max_bytes: max_mb * 1024 * 1024 };
    let code = match capture::run(&options, command) {
        Err(e) => {
            eprintln!("atto-index: {e}");
            125
        }
        Ok(done) => {
            // Standard output belongs to the command.
            eprintln!("atto-index: {}", done.summary);
            if let Some(problem) = done.problem {
                eprintln!("atto-index: the record of this run is incomplete: {problem}");
            }
            #[cfg(unix)]
            let signal = std::os::unix::process::ExitStatusExt::signal(&done.status);
            #[cfg(not(unix))]
            let signal: Option<i32> = None;
            done.status.code().unwrap_or_else(|| 128 + signal.unwrap_or(0))
        }
    };
    std::process::exit(code)
}

/// These need no static index.
pub fn ask(raw: &[String]) -> Result<Value, String> {
    let mut words: Vec<&str> = Vec::new();
    let (mut root, mut db, mut max) = (PathBuf::from("."), None, None);
    let mut rest = raw.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--json" => {}
            "--root" => root = PathBuf::from(rest.next().ok_or(QUERY)?),
            "--db" => db = Some(PathBuf::from(rest.next().ok_or(QUERY)?)),
            "--max" => max = Some(rest.next().and_then(|n| n.parse::<u64>().ok()).ok_or(QUERY)?),
            flag if flag.starts_with("--") => return Err(QUERY.into()),
            word => words.push(word),
        }
    }
    let (tool, names): (_, &[&str]) = match words[0] {
        "runs" => ("atto_index_runs", &["run"]),
        "run-diff" => ("atto_index_run_diff", &["before", "after"]),
        _ => ("atto_index_run_function", &["target", "run"]),
    };
    if words.len() > names.len() + 1 || (words[0] == "run-function" && words.len() < 2) {
        return Err(QUERY.into());
    }
    let mut args = json!({});
    for (name, value) in names.iter().zip(&words[1..]) {
        args[*name] = json!(value);
    }
    if let Some(max) = max {
        args["limit"] = json!(max);
    }
    let db = db.unwrap_or_else(|| update::default_db(&root));
    query(&path_beside(&db), tool, &args)
}

const RACES: &str = "usage: atto-index races [TARGET] [--max N] | races ingest REPORT.json   [--root DIR] [--db PATH]";

/// Stores a race report, or asks about the stored races.
pub fn races(raw: &[String]) -> Result<Value, String> {
    let mut words: Vec<&str> = Vec::new();
    let (mut root, mut db, mut max) = (PathBuf::from("."), None, None);
    let mut rest = raw.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--json" => {}
            "--root" => root = PathBuf::from(rest.next().ok_or(RACES)?),
            "--db" => db = Some(PathBuf::from(rest.next().ok_or(RACES)?)),
            "--max" => max = Some(rest.next().and_then(|n| n.parse::<u64>().ok()).ok_or(RACES)?),
            flag if flag.starts_with("--") => return Err(RACES.into()),
            word => words.push(word),
        }
    }
    let db = db.unwrap_or_else(|| update::default_db(&root));
    let stored = atto_index::races::path_beside(&db);
    if let ["ingest", report] = words[..] {
        return atto_index::races::ingest(&stored, std::path::Path::new(report));
    }
    if words.len() > 1 || words == ["ingest"] {
        return Err(RACES.into());
    }
    let mut args = json!({});
    if let Some(target) = words.first() {
        args["target"] = json!(target);
    }
    if let Some(max) = max {
        args["limit"] = json!(max);
    }
    let index = if db.is_file() { Some(atto_index::store::Store::open_readonly(&db)?) } else { None };
    atto_index::races::query(&stored, index.as_ref().map(|store| &store.conn), Some(&root), &args)
}
