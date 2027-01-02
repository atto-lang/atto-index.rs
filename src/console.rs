//! What the local web console shows and the few things it may do.
//!
//! The HTTP side (`src/local_web.rs`) checks who is asking before any of this
//! runs. A request can only name a page, a query in the console's own typed
//! language, one of two kinds of refresh, or a session to disconnect. Paths,
//! the compiler and SQL always come from the operator who started the console.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::agents::{self, Registry, Revoked};
use crate::runs::now_ms;
use crate::store::Store;
use crate::update::{self, Progress};
use crate::{err, Result};

const LISTED_FILES: usize = 20;
const LISTED_SESSIONS: usize = 40;
const CONTROL_OFF: &str =
    "Controls are off. Start the console with --allow-control to turn them on.";

pub struct Options {
    pub db: PathBuf,
    /// The workspace, when the operator named one. Without it the console
    /// cannot tell whether the index is up to date, and cannot refresh it.
    pub root: Option<PathBuf>,
    pub attoc: PathBuf,
    pub attach: Vec<(String, PathBuf)>,
    pub allow_control: bool,
}

/// Every request the console answers. All of them need the token.
pub const ENDPOINTS: [&str; 7] = [
    "/api/schema",
    "/api/query",
    "/api/overview",
    "/api/agents",
    "/api/server",
    "/api/refresh",
    "/api/disconnect",
];

pub struct Console {
    options: Options,
    registry: PathBuf,
    counts: Mutex<Option<(CountsKey, Value)>>,
    freshness: Arc<Mutex<Freshness>>,
    job: Arc<Mutex<Option<Job>>>,
}

/// Generation, size and write time of the database the counts came from.
type CountsKey = (i64, u64, i64);

#[derive(Default)]
struct Freshness {
    running: bool,
    /// The answer, the generation it is about, when it was made, how long it took.
    last: Option<(Value, i64, Instant, Duration)>,
}

struct Job {
    number: u64,
    all: bool,
    started_ms: i64,
    progress: Arc<Progress>,
    done: Option<(i64, Result<Value>)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

fn shell_quote(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/._-=:@%+,".contains(&b);
    if !text.is_empty() && text.bytes().all(plain) {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

fn first(files: &Value) -> Value {
    let all = files.as_array().map(Vec::as_slice).unwrap_or_default();
    json!({"count": all.len(), "files": all.iter().take(LISTED_FILES).collect::<Vec<_>>()})
}

impl Console {
    /// Fails for an index or attachment that cannot be read. A missing index
    /// is fine: the console says so and can make one.
    pub fn new(mut options: Options) -> Result<Console> {
        options.db = std::path::absolute(&options.db).map_err(err)?;
        if let Some(root) = &mut options.root {
            *root = root
                .canonicalize()
                .map_err(|e| format!("{}: {e}", root.display()))?;
        }
        for (_, path) in &mut options.attach {
            *path = path
                .canonicalize()
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let console = Console {
            registry: agents::registry_path(&options.db)?,
            options,
            counts: Mutex::new(None),
            freshness: Arc::default(),
            job: Arc::default(),
        };
        if console.options.db.exists() {
            console.store()?;
        } else {
            let store = Store::open_memory()?;
            console.attach(&store)?;
        }
        Ok(console)
    }

    fn attach(&self, store: &Store) -> Result<()> {
        for (alias, path) in &self.options.attach {
            store.attach_readonly(alias, path)?;
        }
        Ok(())
    }

    /// Opened for each request, so a rebuilt database is picked up.
    fn store(&self) -> Result<Store> {
        let store = Store::open_readonly(&self.options.db)?;
        self.attach(&store)?;
        Ok(store)
    }

    /// Answer one authorised request with an HTTP status and JSON.
    pub fn handle(&self, path: &str, body: &Value) -> (u16, Value) {
        let refused = |status: u16, why: &str| (status, json!({"error": why}));
        match (path, body) {
            // The live sessions alone, in the shape of a query answer.
            ("/api/query", Value::String(q)) if q == ":sessions" => match self.agents() {
                Ok(mut v) => {
                    if let Some(all) = v["sessions"].as_array_mut() {
                        all.retain(|s| s["state"] != "gone");
                    }
                    (200, json!({"data": v}))
                }
                Err(e) => refused(400, &e),
            },
            ("/api/query", Value::String(q)) => {
                match self.store().and_then(|s| crate::web_queries::query(&s, q)) {
                    Ok(data) => (200, json!({"data": data})),
                    Err(e) => refused(400, &e),
                }
            }
            ("/api/schema", Value::Null) => (200, crate::web_queries::schema()),
            ("/api/overview", Value::Null) => (200, self.overview()),
            ("/api/server", Value::Null) => (200, self.server()),
            ("/api/agents", Value::Null) => match self.agents() {
                Ok(v) => (200, v),
                Err(e) => refused(503, &format!("The agent registry cannot be read: {e}")),
            },
            ("/api/refresh" | "/api/disconnect", _) if !self.options.allow_control => {
                refused(403, CONTROL_OFF)
            }
            ("/api/refresh", Value::String(kind)) if matches!(kind.as_str(), "changed" | "all") => {
                self.refresh(kind == "all")
            }
            ("/api/disconnect", Value::String(id))
                if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                match Registry::revoke(&self.registry, id) {
                    Ok(Revoked::Asked) => (202, json!({"asked": true})),
                    Ok(Revoked::Gone) => refused(409, "This agent is already gone."),
                    Ok(Revoked::Unknown) => refused(404, "There is no such agent session."),
                    Err(e) => refused(503, &format!("The agent registry cannot be written: {e}")),
                }
            }
            _ if ENDPOINTS.contains(&path) => refused(400, "unexpected request body"),
            _ => refused(404, "not found"),
        }
    }

    fn agents(&self) -> Result<Value> {
        agents::list(&self.registry, LISTED_SESSIONS)
    }

    fn overview(&self) -> Value {
        let index = self.index();
        let freshness = match index["generation"].as_i64() {
            Some(generation) => self.freshness(generation),
            None => json!({"state": "unknown", "reason": "There is no readable index yet."}),
        };
        let o = &self.options;
        let refresh_reason = match (o.allow_control, &o.root) {
            (false, _) => Some(CONTROL_OFF),
            (true, None) => Some("Start the console with --root to refresh the index."),
            (true, Some(_)) => None,
        };
        json!({
            "now_ms": now_ms(), "version": env!("CARGO_PKG_VERSION"),
            "workspace": o.root, "database": o.db,
            "index": index, "freshness": freshness,
            "control": {"allowed": o.allow_control, "reason": (!o.allow_control).then_some(CONTROL_OFF),
                "refresh_reason": refresh_reason, "compiler": o.attoc},
            "job": self.job(),
        })
    }

    fn index(&self) -> Value {
        if !self.options.db.exists() {
            return json!({"exists": false});
        }
        self.read_index()
            .unwrap_or_else(|e| json!({"exists": true, "error": clip(&e, 400)}))
    }

    fn read_index(&self) -> Result<Value> {
        let mut size = 0;
        let mut written = 0;
        for suffix in ["", "-wal"] {
            let mut file = self.options.db.clone().into_os_string();
            file.push(suffix);
            // An empty log only means that someone opened the database.
            if let Some(md) = std::fs::metadata(&file).ok().filter(|m| m.len() > 0) {
                size += md.len();
                let at = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                written = written.max(at.map_or(0, |d| d.as_millis() as i64));
            }
        }
        let store = self.store()?;
        let key = (store.generation()?, size, written);
        if let Some((known, counts)) = &*lock(&self.counts) {
            if *known == key {
                return Ok(counts.clone());
            }
        }
        let mut counts = store.read_snapshot(|s| read_counts(&s.conn))?;
        counts["exists"] = json!(true);
        counts["generation"] = json!(key.0);
        counts["size_bytes"] = json!(size);
        counts["written_ms"] = json!(written);
        *lock(&self.counts) = Some((key, counts.clone()));
        Ok(counts)
    }

    /// Hashing every source can take a while, so it runs beside the requests
    /// and no more than about a twentieth of the time.
    fn freshness(&self, generation: i64) -> Value {
        let Some(root) = self.options.root.clone() else {
            return json!({"state": "unknown", "reason": "Start the console with --root to compare the index with the source files."});
        };
        let mut known = lock(&self.freshness);
        let due = known.last.as_ref().is_none_or(|(_, about, at, took)| {
            *about != generation || at.elapsed() > (*took * 20).max(Duration::from_secs(3))
        });
        if due && !known.running {
            let (shared, db) = (self.freshness.clone(), self.options.db.clone());
            let start = move || {
                let begun = Instant::now();
                let answer = check_freshness(&db, &root)
                    .unwrap_or_else(|e| json!({"state": "unknown", "reason": clip(&e, 400)}));
                let mut known = lock(&shared);
                known.running = false;
                known.last = Some((answer, generation, Instant::now(), begun.elapsed()));
            };
            known.running = std::thread::Builder::new().spawn(start).is_ok();
        }
        match &known.last {
            Some((answer, about, ..)) if *about == generation => answer.clone(),
            _ => json!({"state": "checking"}),
        }
    }

    fn refresh(&self, all: bool) -> (u16, Value) {
        let Some(root) = self.options.root.clone() else {
            return (
                409,
                json!({"error": "Start the console with --root to refresh the index."}),
            );
        };
        let mut job = lock(&self.job);
        if job.as_ref().is_some_and(|j| j.done.is_none()) {
            return (409, json!({"error": "A refresh is already running."}));
        }
        let number = job.as_ref().map_or(1, |j| j.number + 1);
        let progress = Arc::new(Progress::default());
        let (shared, db, watched) = (self.job.clone(), self.options.db.clone(), progress.clone());
        let options = update::UpdateOptions {
            root,
            attoc: self.options.attoc.clone(),
            jobs: update::default_jobs(),
            force: all,
            compiler_git_sha: None,
        };
        let run = move || {
            let work = || update::update_watched(&mut Store::open(&db)?, &options, false, &watched);
            // A panic must not leave "running" on the screen for ever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err("the updater stopped unexpectedly".into()));
            if let Some(job) = &mut *lock(&shared) {
                job.done = Some((now_ms(), result));
            }
        };
        if let Err(e) = std::thread::Builder::new()
            .name("refresh".into())
            .spawn(run)
        {
            return (
                503,
                json!({"error": format!("cannot start the refresh: {e}")}),
            );
        }
        *job = Some(Job {
            number,
            all,
            started_ms: now_ms(),
            progress,
            done: None,
        });
        (202, json!({"job": number}))
    }

    fn job(&self) -> Value {
        let job = lock(&self.job);
        let Some(j) = &*job else {
            return Value::Null;
        };
        let mut v = json!({
            "number": j.number, "all": j.all, "started_ms": j.started_ms,
            "to_compile": j.progress.to_compile.load(Ordering::Relaxed),
            "compiled": j.progress.compiled.load(Ordering::Relaxed),
            "state": match &j.done { None => "running", Some((_, Ok(_))) => "done", Some((_, Err(_))) => "failed" },
        });
        if let Some((at, result)) = &j.done {
            v["finished_ms"] = json!(at);
            match result {
                Ok(report) => {
                    let declined = report["source_only"].as_array().map_or(0, Vec::len);
                    v["result"] = json!({"scanned": report["scanned"], "unchanged": report["unchanged"], "reindexed": report["reindexed"],
                        "removed": report["removed"], "declined": declined, "generation": report["generation"], "elapsed_ms": report["elapsed_ms"]});
                }
                Err(e) => v["error"] = json!(clip(e, 2000)),
            }
        }
        v
    }

    /// The tools agents get, and how to connect one to this very index.
    fn server(&self) -> Value {
        let o = &self.options;
        let text = |p: &Path| p.display().to_string();
        let exe = std::env::current_exe()
            .and_then(|p| p.canonicalize())
            .map_or_else(|_| "atto-index".into(), |p| text(&p));
        let mut args: Vec<String> = vec!["serve".into(), "--mcp".into()];
        if let Some(root) = &o.root {
            args.extend(["--root".into(), text(root)]);
        }
        if o.root
            .as_ref()
            .is_none_or(|r| update::default_db(r) != o.db)
        {
            args.extend(["--db".into(), text(&o.db)]);
        }
        for (alias, path) in &o.attach {
            args.extend(["--attach".into(), format!("{alias}={}", text(path))]);
        }
        let setups = |args: &[String]| {
            let command: Vec<String> = ["claude", "mcp", "add", "atto-index", "--", &exe]
                .into_iter()
                .map(String::from)
                .chain(args.iter().cloned())
                .collect();
            json!({
                "json": format!(
                    "{{\n  \"mcpServers\": {{\n    \"atto-index\": {{\n      \"command\": {},\n      \"args\": {}\n    }}\n  }}\n}}",
                    json!(exe), json!(args)),
                "claude": command.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "),
            })
        };
        let plain = setups(&args);
        let refreshing = o.root.is_some().then(|| {
            args.push("--auto-refresh".into());
            if let Ok(attoc) = update::resolve_attoc(&o.attoc) {
                args.extend(["--attoc".into(), text(&attoc)]);
            }
            setups(&args)
        });
        json!({"name": "atto-index", "version": env!("CARGO_PKG_VERSION"), "transport": "stdio",
            "protocols": ["2025-06-18", "2025-03-26"], "tools": catalog(&o.attach),
            "setup": plain, "setup_refreshing": refreshing})
    }
}

/// Every tool the MCP server can offer, and whether the operator has to allow
/// it with `--allow-pr`.
fn catalog(attach: &[(String, PathBuf)]) -> Value {
    let list = |v: Value| v.as_array().cloned().unwrap_or_default();
    let always = list(crate::mcp::configured_tools(false, true, attach));
    let describe = |t: &Value| {
        let schema = &t["inputSchema"];
        let arguments: Vec<&String> = schema["properties"]
            .as_object()
            .into_iter()
            .flat_map(|p| p.keys())
            .collect();
        json!({"name": t["name"], "description": t["description"], "arguments": arguments, "required": schema["required"],
            "needs_allow_pr": !always.iter().any(|a| a["name"] == t["name"])})
    };
    list(crate::mcp::configured_tools(true, true, attach))
        .iter()
        .map(describe)
        .collect()
}

fn read_counts(conn: &rusqlite::Connection) -> Result<Value> {
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(err);
    let mut compilers: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut st = conn
        .prepare("SELECT compiler, compiler_version, count(*) FROM units GROUP BY 1, 2")
        .map_err(err)?;
    let mut rows = st.query([]).map_err(err)?;
    while let Some(r) = rows.next().map_err(err)? {
        let key: (String, String) = (r.get(0).map_err(err)?, r.get(1).map_err(err)?);
        compilers.insert(key, r.get(2).map_err(err)?);
    }
    let mut st = conn
        .prepare(
            "SELECT path, diagnostic FROM units WHERE outcome='rejected' ORDER BY path LIMIT ?1",
        )
        .map_err(err)?;
    let rejected = st
        .query_map([LISTED_FILES as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
        .map_err(err)?
        .map(|row| {
            let (path, diagnostic) = row.map_err(err)?;
            let d: Value = diagnostic.and_then(|d| serde_json::from_str(&d).ok()).unwrap_or_default();
            let text = |k: &str| d[k].as_str().map(|s| clip(s, 300));
            Ok(json!({"file": path, "code": text("code"), "message": text("message"), "line": d["line"].as_i64()}))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "units": count("SELECT count(*) FROM units")?,
        "lines": count("SELECT coalesce(sum(lines),0) FROM units")?,
        "rejected_units": count("SELECT count(*) FROM units WHERE outcome='rejected'")?,
        "functions": count("SELECT count(*) FROM functions")?,
        "calls": count("SELECT count(*) FROM calls")?,
        "flows": count("SELECT count(*) FROM flows")?,
        "rejected": rejected,
        "compilers": compilers.into_iter().take(LISTED_FILES).map(|((name, version), files)| json!({"name": name, "version": version, "files": files})).collect::<Vec<_>>(),
    }))
}

fn check_freshness(db: &Path, root: &Path) -> Result<Value> {
    let v = update::staleness(&Store::open_readonly(db)?, root)?;
    Ok(json!({
        "state": if v["fresh"] == true { "fresh" } else { "changed" }, "checked_ms": now_ms(),
        "changed": first(&v["stale"]), "new": first(&v["unindexed"]), "deleted": first(&v["missing"]),
    }))
}
