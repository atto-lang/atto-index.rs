//! Races found by `atto test --race` and `--fuzz`, tied to the source that was
//! tested. They live in `races.sqlite` beside the static index, never inside
//! it; see `docs/RACES_V1.md`.

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{err, Result};

const SCHEMA: &str = include_str!("../schema/races_v1.sql");
const VERSION: i64 = 1;
const MAX_REPORT: u64 = 32 * 1024 * 1024;
const MAX_TEXT: usize = 64 * 1024;
/// Tests kept for each program, besides those that a race refers to.
const KEEP: i64 = 20;

pub fn path_beside(static_db: &Path) -> PathBuf {
    static_db.with_file_name("races.sqlite")
}

fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    crate::runs::private_file(path)?;
    let conn = Connection::open(path).map_err(err)?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(err)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
    if version != 0 && version != VERSION {
        return Err(format!("{} was written by another version of atto-index", path.display()));
    }
    conn.execute_batch("PRAGMA trusted_schema=OFF;").map_err(err)?;
    if version == 0 {
        conn.execute_batch(&format!("BEGIN IMMEDIATE; {SCHEMA} PRAGMA user_version={VERSION}; COMMIT;")).map_err(err)?;
    }
    Ok(conn)
}

fn open_readonly(path: &Path) -> Result<Option<Connection>> {
    if !path.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(err)?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(err)?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;").map_err(err)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
    if version != VERSION {
        return Err("the race file was written by another version of atto-index".into());
    }
    Ok(Some(conn))
}

/// One object of a report, with errors that name the missing part.
struct Part<'a>(&'a Value);

impl<'a> Part<'a> {
    fn text(&self, name: &str) -> Result<&'a str> {
        let text = self.0.get(name).and_then(Value::as_str).ok_or_else(|| format!("the report has no text {name}"))?;
        if text.len() > MAX_TEXT {
            return Err(format!("{name} is longer than {MAX_TEXT} bytes"));
        }
        Ok(text)
    }
    fn maybe(&self, name: &str) -> Result<Option<&'a str>> {
        if self.0.get(name).is_none_or(Value::is_null) { Ok(None) } else { self.text(name).map(Some) }
    }
    fn number(&self, name: &str) -> Result<i64> {
        self.0.get(name).and_then(Value::as_i64).filter(|n| *n >= 0).ok_or_else(|| format!("the report has no number {name}"))
    }
    fn flag(&self, name: &str) -> Result<bool> {
        self.0.get(name).and_then(Value::as_bool).ok_or_else(|| format!("the report has no flag {name}"))
    }
    fn list(&self, name: &str) -> Result<&'a Vec<Value>> {
        self.0.get(name).and_then(Value::as_array).filter(|list| list.len() <= 10_000).ok_or_else(|| format!("the report has no list {name}"))
    }
    /// A list as stored text, so that a query can return it as it was.
    fn stored(&self, name: &str) -> Result<String> {
        let text = Value::Array(self.list(name)?.clone()).to_string();
        if text.len() > 4 * MAX_TEXT { Err(format!("{name} is too long")) } else { Ok(text) }
    }
}

/// Paths are stored as the index has them: relative to the root.
fn relative(path: &str) -> Result<&str> {
    let path = path.trim_start_matches("./");
    let plain = !path.is_empty() && !Path::new(path).is_absolute() && !path.split('/').any(|part| part == "..");
    if plain { Ok(path) } else { Err(format!("{path:?} is not a file inside the project")) }
}

/// Stores an `atto-race-report/1`. All of it, or nothing.
pub fn ingest(path: &Path, report: &Path) -> Result<Value> {
    let size = std::fs::metadata(report).map_err(|e| format!("{}: {e}", report.display()))?.len();
    if size > MAX_REPORT {
        return Err(format!("{} is larger than {MAX_REPORT} bytes", report.display()));
    }
    let bytes = std::fs::read(report).map_err(err)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", report.display()))?;
    let report = Part(&value);
    if report.text("schema")? != "atto-race-report/1" {
        return Err("this is not an atto-race-report/1 file".into());
    }
    let (mode, compiler, at) = (report.text("mode")?, report.text("compiler")?, report.number("unix_ms")?);
    let mut conn = open(path)?;
    let tx = conn.transaction().map_err(err)?;
    let (mut programs, mut found, mut cleared) = (0, 0, 0);
    for program in report.list("programs")?.iter().map(Part) {
        let file = relative(program.text("path")?)?;
        let sha = program.text("sha256")?;
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{file} has no sha256"));
        }
        let (arguments, stdin, exhaustive) = (program.stored("arguments")?, program.text("stdin")?, program.flag("exhaustive")?);
        tx.execute(
            "INSERT INTO race_tests_v1(path,sha256,compiler,mode,status,arguments,stdin,runs,orders,outcomes,exhaustive,limits,elapsed_ms,tested_unix_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![file, sha, compiler, mode, program.text("status")?, arguments, stdin, program.number("runs")?, program.number("orders")?,
                program.number("outcomes")?, exhaustive, program.stored("limits")?, program.number("elapsed_ms")?, at],
        ).map_err(err)?;
        let seq = tx.last_insert_rowid();
        programs += 1;
        for finding in program.list("findings")?.iter().map(Part) {
            let other = finding.0.get("other").filter(|other| !other.is_null()).map(Value::to_string);
            tx.execute(
                "INSERT INTO race_findings_v1 VALUES(?1,?2,?3,?4,?5,?6,?7,?7,NULL,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
                 ON CONFLICT(path,compiler,class,subject) DO UPDATE SET last_seq=excluded.last_seq, cleared_seq=NULL,
                   actor=excluded.actor, field=excluded.field, arguments=excluded.arguments, stdin=excluded.stdin,
                   schedule=excluded.schedule, failed=excluded.failed, replayed=excluded.replayed, allowed=excluded.allowed,
                   message=excluded.message, result=excluded.result, other=excluded.other, steps=excluded.steps, places=excluded.places",
                params![file, compiler, finding.text("class")?, finding.text("subject")?, finding.maybe("actor")?, finding.maybe("field")?, seq,
                    finding.stored("arguments")?, finding.text("stdin")?, finding.text("schedule")?, finding.flag("failed")?,
                    finding.flag("replayed")?, finding.flag("allowed")?, finding.text("message")?, finding.text("result")?, other,
                    finding.stored("steps")?, finding.stored("places")?],
            ).map_err(err)?;
            found += 1;
        }
        if exhaustive && mode == "race" {
            cleared += tx.execute(
                "UPDATE race_findings_v1 SET cleared_seq=?1 WHERE path=?2 AND compiler=?3 AND arguments=?4 AND stdin=?5 AND last_seq<?1 AND cleared_seq IS NULL",
                params![seq, file, compiler, arguments, stdin],
            ).map_err(err)?;
        }
        tx.execute(
            "DELETE FROM race_tests_v1 WHERE path=?1 AND compiler=?2
               AND seq NOT IN (SELECT seq FROM race_tests_v1 WHERE path=?1 AND compiler=?2 ORDER BY seq DESC LIMIT ?3)
               AND NOT EXISTS(SELECT 1 FROM race_findings_v1 f WHERE race_tests_v1.seq IN (f.first_seq, f.last_seq, f.cleared_seq))",
            params![file, compiler, KEEP],
        ).map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(json!({"programs": programs, "races": found, "cleared": cleared, "stored_in": path.display().to_string()}))
}

/// What the tested source is now: `same`, `changed`, or `unknown` when the
/// file is neither indexed nor readable.
fn source_state(index: Option<&Connection>, root: Option<&Path>, path: &str, sha: &str) -> Result<&'static str> {
    let on_disk = root.and_then(|root| std::fs::read(root.join(path)).ok()).map(|bytes| crate::update::hex_sha256(&bytes));
    let now = match (on_disk, index) {
        (Some(sha), _) => Some(sha),
        (None, Some(index)) => index.query_row("SELECT source FROM units WHERE path=?1", [path], |r| r.get::<_, String>(0))
            .optional().map_err(err)?.map(|source| crate::update::hex_sha256(source.as_bytes())),
        _ => None,
    };
    Ok(match now {
        Some(now) if now == sha => "same",
        Some(_) => "changed",
        None => "unknown",
    })
}

const FINDING: &str = "SELECT f.path, f.compiler, f.class, f.subject, f.actor, f.field, f.cleared_seq IS NOT NULL, f.arguments, f.stdin,
    f.schedule, f.failed, f.replayed, f.allowed, f.message, f.result, f.other, f.steps, f.places,
    t.sha256, t.tested_unix_ms, s.tested_unix_ms, c.tested_unix_ms
  FROM race_findings_v1 f JOIN race_tests_v1 t ON t.seq=f.last_seq JOIN race_tests_v1 s ON s.seq=f.first_seq
  LEFT JOIN race_tests_v1 c ON c.seq=f.cleared_seq";

struct Finding {
    path: String,
    subject: String,
    actor: Option<String>,
    class: String,
    cleared: bool,
    allowed: bool,
    sha256: String,
    json: Value,
}

fn findings(conn: &Connection) -> Result<Vec<Finding>> {
    let mut st = conn.prepare(&format!("{FINDING} ORDER BY f.cleared_seq IS NOT NULL, f.allowed, NOT f.failed, f.path, f.class, f.subject")).map_err(err)?;
    let rows = st.query_map([], |r| {
        let list = |at: usize| -> rusqlite::Result<Value> { Ok(serde_json::from_str(&r.get::<_, String>(at)?).unwrap_or(Value::Null)) };
        let path: String = r.get(0)?;
        let places = list(17)?;
        let lines: Vec<Value> = places.as_array().into_iter().flatten()
            .map(|place| json!({"at": format!("{path}:{}", place["line"]), "access": place["access"]})).collect();
        let (stdin, arguments) = (r.get::<_, String>(8)?, list(7)?);
        let mut json = json!({
            "class": r.get::<_, String>(2)?, "on": r.get::<_, String>(3)?, "file": path, "message": r.get::<_, String>(13)?,
            "lines": lines, "how": list(16)?, "result": r.get::<_, String>(14)?, "fails": r.get::<_, bool>(10)?,
            "schedule": r.get::<_, String>(9)?, "repeats": r.get::<_, bool>(11)?, "compiler": r.get::<_, String>(1)?,
            "first_seen_unix_ms": r.get::<_, i64>(20)?, "last_seen_unix_ms": r.get::<_, i64>(19)?,
        });
        if let Some(other) = r.get::<_, Option<String>>(15)?.and_then(|text| serde_json::from_str::<Value>(&text).ok()) {
            json["in_another_order"] = other["result"].clone();
        }
        if !stdin.is_empty() { json["stdin"] = json!(stdin); }
        if arguments.as_array().is_some_and(|list| !list.is_empty()) { json["arguments"] = arguments; }
        if let Some(at) = r.get::<_, Option<i64>>(21)? { json["cleared_unix_ms"] = json!(at); }
        Ok(Finding {
            path: r.get(0)?, subject: r.get(3)?, actor: r.get(4)?, class: r.get(2)?, cleared: r.get(6)?, allowed: r.get(12)?,
            sha256: r.get(18)?, json,
        })
    }).map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

impl Finding {
    fn matches(&self, target: &str) -> bool {
        let file = |name: &str| self.path == name || self.path.ends_with(&format!("/{name}"));
        if let Some((name, line)) = target.rsplit_once(':').filter(|(_, line)| line.parse::<u32>().is_ok()) {
            let at = format!(":{line}");
            return file(name) && self.json["lines"].as_array().into_iter().flatten().any(|one| one["at"].as_str().is_some_and(|text| text.ends_with(&at)));
        }
        // `Account.receive` asks about the actor, `Account.balance` about a field.
        let owner = target.split('.').next().unwrap_or(target);
        let on_field = self.subject == target;
        let on_actor = self.actor.as_deref() == Some(target) || self.subject == target;
        let member = target.contains('.') && self.actor.as_deref() == Some(owner)
            && matches!(target.rsplit('.').next(), Some("receive" | "init" | "tear_down"));
        file(target) || on_field || on_actor || member || self.class == target
    }

    fn state(&self, source: &str) -> &'static str {
        match (self.cleared, self.allowed, source) {
            (true, _, _) => "fixed",
            (_, true, _) => "allowed",
            (_, _, "changed") => "source changed, test again",
            _ => "open",
        }
    }
}

/// Line of the actor's declaration, when the index has this file.
fn declared(index: Option<&Connection>, finding: &Finding) -> Result<Option<i64>> {
    let (Some(index), Some(actor)) = (index, &finding.actor) else { return Ok(None) };
    index.query_row(
        "SELECT s.line FROM code_symbols_v1 s JOIN units u ON u.id=s.unit_id WHERE u.path=?1 AND s.name=?2 AND s.kind IN ('actor','supervisor') ORDER BY s.line LIMIT 1",
        [&finding.path, actor], |r| r.get(0),
    ).optional().map_err(err)
}

/// The `atto_index_races` query.
pub fn query(path: &Path, index: Option<&Connection>, root: Option<&Path>, args: &Value) -> Result<Value> {
    let Some(conn) = open_readonly(path)? else {
        return Err("no race tests are stored here yet; run `atto test --race FILE.atto` and then `atto-index races ingest .atto/test/race-report.json`".into());
    };
    let target = args.get("target").and_then(Value::as_str);
    let limit = args.get("limit").and_then(Value::as_u64).map_or(20, |n| n as usize);
    let mut shown = Vec::new();
    let mut counts = std::collections::BTreeMap::new();
    for mut finding in findings(&conn)?.into_iter().filter(|finding| target.is_none_or(|target| finding.matches(target))) {
        let source = source_state(index, root, &finding.path, &finding.sha256)?;
        let state = finding.state(source);
        *counts.entry(state).or_insert(0) += 1;
        if shown.len() < limit {
            finding.json["state"] = json!(state);
            finding.json["source"] = json!(source);
            if let Some(line) = declared(index, &finding)? {
                finding.json["actor_declared_at"] = json!(format!("{}:{line}", finding.path));
            }
            shown.push(finding.json);
        }
    }
    let mut st = conn.prepare(
        "SELECT t.path, t.compiler, t.mode, t.status, t.runs, t.orders, t.outcomes, t.exhaustive, t.limits, t.tested_unix_ms, t.sha256
           FROM race_tests_v1 t WHERE t.seq=(SELECT max(seq) FROM race_tests_v1 n WHERE n.path=t.path AND n.compiler=t.compiler)
          ORDER BY t.seq DESC").map_err(err)?;
    let rows = st.query_map([], |r| {
        let limits: Value = serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or(Value::Null);
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(10)?, json!({
            "file": r.get::<_, String>(0)?, "compiler": r.get::<_, String>(1)?, "mode": r.get::<_, String>(2)?, "status": r.get::<_, String>(3)?,
            "runs": r.get::<_, i64>(4)?, "orders": r.get::<_, i64>(5)?, "different_results": r.get::<_, i64>(6)?,
            "every_order_seen": r.get::<_, bool>(7)?, "not_tried": limits, "tested_unix_ms": r.get::<_, i64>(9)?,
        })))
    }).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    let mut tests = Vec::new();
    let files: std::collections::BTreeSet<&str> = shown.iter().filter_map(|one| one["file"].as_str()).collect();
    for (path, sha, mut test) in rows {
        let wanted = target.is_none_or(|target| files.contains(path.as_str()) || path == target || path.ends_with(&format!("/{target}")));
        if wanted && tests.len() < limit {
            test["source"] = json!(source_state(index, root, &path, &sha)?);
            tests.push(test);
        }
    }
    Ok(json!({
        "races": shown, "total": counts.values().sum::<usize>(), "by_state": counts, "latest_tests": tests,
        "note": "A program without a race here was clean only in the orders and with the input that its test tried; every_order_seen says whether that was all of them. Programs that are not listed were not tested.",
    }))
}

/// Open races of one actor, for `about`.
pub fn of_actor(index: &Connection, path: &str, actor: &str) -> Result<Vec<Value>> {
    let Some(db) = index.path().filter(|path| !path.is_empty()) else { return Ok(Vec::new()) };
    let Some(conn) = open_readonly(&path_beside(Path::new(db)))? else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for finding in findings(&conn)?.into_iter().filter(|one| one.path == path && one.actor.as_deref() == Some(actor) && !one.cleared) {
        let state = finding.state(source_state(Some(index), None, &finding.path, &finding.sha256)?);
        out.push(json!({"class": finding.class, "on": finding.subject, "state": state, "message": finding.json["message"],
            "lines": finding.json["lines"], "schedule": finding.json["schedule"]}));
    }
    Ok(out)
}
