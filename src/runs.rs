//! Logs and traces of programs run on this machine, tied to the exact source
//! that ran. `capture` records a run; this module stores runs and answers
//! questions about them.
//!
//! Runs live in `runs.sqlite` beside the static index, never inside it.
//! Program output is reduced to templates and keyed hashes before it is
//! stored; see `docs/LOCAL_RUNS_V1.md`.

pub mod capture;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{err, Result};

const SCHEMA: &str = include_str!("../schema/runs_v1.sql");
const VERSION: i64 = 1;
/// OpenTelemetry severity numbers from which a message counts as an error.
const ERROR: i64 = 17;
/// A live run saves its progress every second.
const STALE_MS: i64 = 10_000;

pub fn path_beside(static_db: &Path) -> PathBuf {
    static_db.with_file_name("runs.sqlite")
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub struct Runs {
    pub(crate) conn: Connection,
}

struct Header {
    seq: i64,
    run_id: String,
    command_hash: String,
    source: String,
    good: bool,
    ended: bool,
    dropped: i64,
    json: Value,
}

#[derive(Clone)]
struct Message {
    key: String,
    severity: Option<i64>,
    count: i64,
    json: Value,
}

impl Runs {
    /// Open for recording, creating an owner-only file if there is none.
    pub fn open(path: &Path) -> Result<Runs> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
        private_file(path)?;
        let conn = Connection::open(path).map_err(err)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(err)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
        if version != 0 && version != VERSION {
            return Err(format!("{} was written by another version of atto-index", path.display()));
        }
        // Must precede the first table to take effect.
        conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;").map_err(err)?;
        if version == 0 {
            conn.execute_batch(&format!("BEGIN IMMEDIATE; {SCHEMA} PRAGMA user_version={VERSION}; COMMIT;")).map_err(err)?;
        }
        Ok(Runs { conn })
    }

    pub fn open_readonly(path: &Path) -> Result<Runs> {
        if !path.is_file() {
            return Err("no runs are recorded here yet; record one with `atto-index run -- COMMAND`".into());
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(err)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(err)?;
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;").map_err(err)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
        if version != VERSION {
            return Err("the run file was written by another version of atto-index".into());
        }
        Ok(Runs { conn })
    }

    fn rows<T>(&self, sql: &str, args: impl rusqlite::Params, map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>> {
        let mut st = self.conn.prepare_cached(sql).map_err(err)?;
        let rows = st.query_map(args, map).map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<T>>>().map_err(err)
    }

    /// Newest first.
    pub fn list(&self, limit: usize) -> Result<Value> {
        let total: i64 = self.conn.query_row("SELECT count(*) FROM runs_v1", [], |r| r.get(0)).map_err(err)?;
        let rows = self.rows(&format!("{HEADER} ORDER BY seq DESC LIMIT ?1"), [limit.clamp(1, 500) as i64], header)?;
        Ok(json!({"schema": "atto-index-runs-v1", "total": total,
            "runs": rows.into_iter().map(|h| h.json).collect::<Vec<_>>()}))
    }

    /// `latest`, `last-good`, `last-failed`, a run ID or an unambiguous start of one.
    fn find(&self, which: &str) -> Result<Header> {
        let clause = match which {
            "latest" => "1".to_string(),
            "last-good" => GOOD.to_string(),
            "last-failed" => format!("status<>'running' AND NOT ({GOOD})"),
            _ => {
                let mut hits = self.rows(&format!("{HEADER} WHERE run_id=?1 OR substr(run_id,1,length(?1))=?1 ORDER BY run_id<>?1, seq DESC LIMIT 2"), [which], header)?;
                let exact = hits.first().is_some_and(|h| h.run_id == which);
                return match hits.len() {
                    0 => Err(format!("no run '{which}'; `atto-index runs` lists them")),
                    2 if !exact => Err(format!("'{which}' matches more than one run")),
                    _ => Ok(hits.remove(0)),
                };
            }
        };
        self.conn.query_row(&format!("{HEADER} WHERE {clause} ORDER BY seq DESC LIMIT 1"), [], header).optional().map_err(err)?
            .ok_or_else(|| format!("there is no {} run yet", which.replace('-', " ")))
    }

    fn messages(&self, seq: i64) -> Result<Vec<Message>> {
        self.rows("SELECT message_key, matched, kind, unit, fn_name, line, template, candidates, code, kept_text, stream, severity, count, first_ordinal, first_ms, last_ms FROM run_messages_v1 WHERE seq=?1 ORDER BY first_ordinal, id", [seq], |r| {
            let key: String = r.get(0)?;
            let matched: String = r.get(1)?;
            let severity: Option<i64> = r.get(11)?;
            let count: i64 = r.get(12)?;
            let mut m = Map::new();
            for (name, i) in [("kind", 2), ("unit", 3), ("function", 4), ("template", 6), ("code", 8), ("text", 9), ("stream", 10)] {
                if let Some(v) = r.get::<_, Option<String>>(i)? {
                    m.insert(name.into(), json!(v));
                }
            }
            if let Some(line) = r.get::<_, Option<i64>>(5)? {
                m.insert("line".into(), json!(line));
            }
            if let Some(c) = r.get::<_, Option<String>>(7)?.and_then(|c| serde_json::from_str::<Value>(&c).ok()) {
                m.insert("candidates".into(), c);
            }
            if matched == "none" {
                m.insert("text_hash".into(), json!(key.trim_start_matches("text:")));
            }
            m.insert("match".into(), json!(matched));
            m.insert("severity".into(), json!(severity));
            m.insert("count".into(), json!(count));
            m.insert("first_line_number".into(), json!(r.get::<_, i64>(13)?));
            m.insert("first_ms".into(), json!(r.get::<_, i64>(14)?));
            m.insert("last_ms".into(), json!(r.get::<_, i64>(15)?));
            Ok(Message { key, severity, count, json: Value::Object(m) })
        })
    }

    /// One run: how it ended, its errors in order, what it printed and where
    /// time went.
    pub fn show(&self, which: &str, limit: usize) -> Result<Value> {
        let limit = limit.clamp(1, 1000);
        let run = self.find(which)?;
        let messages = self.messages(run.seq)?;
        let errors: Vec<Value> = messages.iter().filter(|m| m.severity >= Some(ERROR)).map(|m| m.json.clone()).collect();
        let unmatched = messages.iter().filter(|m| m.json["match"] == "none").count();
        let tail = self.rows("SELECT e.ordinal, e.at_ms, m.unit, m.fn_name, m.line, m.template, m.matched, m.code, m.kept_text FROM run_events_v1 e JOIN run_messages_v1 m ON m.seq=e.seq AND m.id=e.message_id WHERE e.seq=?1 ORDER BY e.ordinal DESC LIMIT 10", [run.seq], |r| {
            Ok(json!({"line_number": r.get::<_, i64>(0)?, "at_ms": r.get::<_, i64>(1)?, "unit": r.get::<_, Option<String>>(2)?,
                "function": r.get::<_, Option<String>>(3)?, "line": r.get::<_, Option<i64>>(4)?, "template": r.get::<_, Option<String>>(5)?,
                "match": r.get::<_, String>(6)?, "code": r.get::<_, Option<String>>(7)?, "text": r.get::<_, Option<String>>(8)?}))
        })?;
        let settings = self.settings(run.seq)?;
        let (time, retries) = self.time(run.seq)?;
        Ok(json!({
            "schema": "atto-index-run-v1", "run": run.json,
            "first_error": errors.first(),
            "errors": errors.iter().take(limit).collect::<Vec<_>>(), "errors_total": errors.len(),
            "messages": messages.iter().take(limit).map(|m| &m.json).collect::<Vec<_>>(), "messages_total": messages.len(),
            "messages_without_a_source_line": unmatched,
            "last_lines": tail.into_iter().rev().collect::<Vec<_>>(),
            "time_by_span": time.iter().take(limit).collect::<Vec<_>>(), "retries": retries,
            "settings": settings.iter().map(|(name, hash)| json!({"name": name, "set": hash.is_some()})).collect::<Vec<_>>(),
            "limits": "Output on stdout and stderr is ordered by arrival, which can differ from the order it was written. An error counts only when the line or its statement states a level. Settings are the ones named in source, not proof that they were read.",
        }))
    }

    fn settings(&self, seq: i64) -> Result<BTreeMap<String, Option<String>>> {
        Ok(self.rows("SELECT name, value_hash FROM run_settings_v1 WHERE seq=?1", [seq], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect())
    }

    /// Totals per span name, largest own time first, and spans tried again
    /// under the same parent after a failure.
    fn time(&self, seq: i64) -> Result<(Vec<Value>, Vec<Value>)> {
        struct Span {
            trace: Option<String>,
            id: Option<String>,
            parent: Option<String>,
            name: String,
            place: Value,
            ns: i64,
            ok: bool,
        }
        let spans = self.rows("SELECT trace_id, span_id, parent_id, name, unit, fn_name, line, duration_ns, outcome FROM run_spans_v1 WHERE seq=?1 ORDER BY ordinal", [seq], |r| {
            let unit: Option<String> = r.get(4)?;
            Ok(Span {
                trace: r.get(0)?, id: r.get(1)?, parent: r.get(2)?, name: r.get(3)?,
                place: match unit {
                    Some(unit) => json!({"unit": unit, "function": r.get::<_, Option<String>>(5)?, "line": r.get::<_, Option<i64>>(6)?}),
                    None => Value::Null,
                },
                ns: r.get(7)?, ok: succeeded(&r.get::<_, String>(8)?),
            })
        })?;
        let mut children: BTreeMap<(&Option<String>, &String), i64> = BTreeMap::new();
        for s in &spans {
            if let Some(p) = &s.parent {
                let total = children.entry((&s.trace, p)).or_default();
                *total = total.saturating_add(s.ns);
            }
        }
        let mut names: BTreeMap<&str, (i64, i64, i64, i64, i64, &Value)> = BTreeMap::new();
        let mut attempts: BTreeMap<(&Option<String>, &Option<String>, &str), (i64, i64, bool)> = BTreeMap::new();
        for s in &spans {
            let inner = s.id.as_ref().and_then(|id| children.get(&(&s.trace, id))).copied().unwrap_or(0);
            let n = names.entry(&s.name).or_insert((0, 0, 0, 0, 0, &s.place));
            n.0 += 1;
            n.1 = n.1.saturating_add(s.ns);
            // Children that overlap can add up to more than their parent.
            n.2 = n.2.saturating_add((s.ns - inner).max(0));
            n.3 = n.3.max(s.ns);
            n.4 += i64::from(!s.ok);
            if s.trace.is_some() {
                let a = attempts.entry((&s.trace, &s.parent, &s.name)).or_insert((0, 0, true));
                // Only a try that follows a failure is a retry.
                a.1 += i64::from(a.0 > 0 && !a.2);
                a.0 += 1;
                a.2 = s.ok;
            }
        }
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort_by_key(|(name, n)| (std::cmp::Reverse(n.2), *name));
        let ms = |ns: i64| ns as f64 / 1e6;
        let time = names.iter().map(|(name, n)| json!({"span": name, "count": n.0, "total_ms": ms(n.1), "own_ms": ms(n.2),
            "longest_ms": ms(n.3), "failed": n.4, "source": n.5})).collect();
        let mut retries: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
        for ((_, _, name), (_, again, ok)) in attempts {
            if again > 0 {
                let r = retries.entry(name).or_default();
                r.0 += again;
                r.1 += i64::from(!ok);
            }
        }
        Ok((time, retries.into_iter().map(|(name, (again, gave_up))| json!({"span": name, "retries": again, "still_failed": gave_up})).collect()))
    }

    /// What differs between two runs. Without `before`, the newest successful
    /// earlier run of the same command.
    pub fn diff(&self, before: Option<&str>, after: &str, limit: usize) -> Result<Value> {
        let limit = limit.clamp(1, 500);
        let b = self.find(after)?;
        let a = match before {
            Some(which) => self.find(which)?,
            None => self.conn.query_row(&format!("{HEADER} WHERE {GOOD} AND command_hash=?1 AND seq<?2 ORDER BY seq DESC LIMIT 1"), params![b.command_hash, b.seq], header)
                .optional().map_err(err)?.ok_or("no earlier successful run of the same command; name two runs to compare")?,
        };
        if a.seq == b.seq {
            return Err("a run cannot be compared with itself".into());
        }
        let index = |list: Vec<Message>| list.into_iter().map(|m| (m.key.clone(), m)).collect::<BTreeMap<_, _>>();
        let (left, right) = (index(self.messages(a.seq)?), index(self.messages(b.seq)?));
        let only = |x: &BTreeMap<String, Message>, y: &BTreeMap<String, Message>| {
            let mut v: Vec<Message> = x.iter().filter(|(k, _)| !y.contains_key(*k)).map(|(_, m)| m.clone()).collect();
            v.sort_by_key(|m| (std::cmp::Reverse(m.severity.unwrap_or(0).max(ERROR - 1)), m.json["first_line_number"].as_i64()));
            v
        };
        let (new, gone) = (only(&right, &left), only(&left, &right));
        let errors = |v: &[Message]| v.iter().filter(|m| m.severity >= Some(ERROR)).count();
        let (new_errors, gone_errors) = (errors(&new), errors(&gone));
        let counts: Vec<Value> = right.iter().filter_map(|(k, m)| {
            let old = left.get(k)?.count;
            (old != m.count).then(|| {
                let mut v = m.json.clone();
                v["count_before"] = json!(old);
                v
            })
        }).collect();
        let settings: Vec<Value> = {
            let (l, r) = (self.settings(a.seq)?, self.settings(b.seq)?);
            r.iter().filter_map(|(name, now)| {
                let was = l.get(name)?;
                (was != now).then(|| json!({"name": name, "change": match (was, now) {
                    (None, _) => "now set", (_, None) => "no longer set", _ => "different value" }}))
            }).collect()
        };
        let files = self.rows(
            "SELECT unit, 'changed' FROM run_sources_v1 x JOIN run_sources_v1 y USING(unit) WHERE x.source_sha256=?1 AND y.source_sha256=?2 AND x.unit_sha256<>y.unit_sha256
             UNION ALL SELECT unit, 'added' FROM run_sources_v1 WHERE source_sha256=?2 AND unit NOT IN (SELECT unit FROM run_sources_v1 WHERE source_sha256=?1)
             UNION ALL SELECT unit, 'removed' FROM run_sources_v1 WHERE source_sha256=?1 AND unit NOT IN (SELECT unit FROM run_sources_v1 WHERE source_sha256=?2) ORDER BY 1",
            [&a.source, &b.source], |r| Ok(json!({"unit": r.get::<_, String>(0)?, "change": r.get::<_, String>(1)?})))?;
        let verdict = match (a.ended && b.ended, a.good, b.good) {
            (false, ..) => "a run has no recorded ending",
            (_, false, true) if new_errors == 0 => "fixed",
            (_, false, true) => "fixed, with new errors",
            (_, true, false) => "broke",
            (_, true, true) if new_errors == 0 => "both passed",
            (_, true, true) => "both passed, with new errors",
            (_, false, false) if new_errors + gone_errors == 0 => "still failing the same way",
            _ => "still failing, differently",
        };
        let list = |v: &[Message]| v.iter().take(limit).map(|m| m.json.clone()).collect::<Vec<_>>();
        Ok(json!({
            "schema": "atto-index-run-diff-v1", "verdict": verdict,
            "before": a.json, "after": b.json, "same_command": a.command_hash == b.command_hash,
            "new_errors": new_errors, "errors_gone": gone_errors,
            "new_messages": list(&new), "new_messages_total": new.len(),
            "gone_messages": list(&gone), "gone_messages_total": gone.len(),
            "changed_counts": counts.iter().take(limit).collect::<Vec<_>>(), "changed_counts_total": counts.len(),
            "changed_settings": settings, "changed_files": files.iter().take(limit).collect::<Vec<_>>(), "changed_files_total": files.len(),
            "complete": a.dropped == 0 && b.dropped == 0,
            "limits": "Messages are the same when file, function and template are the same; line numbers may move. A difference between two runs is not by itself the cause of a failure. Lines with no source match compare by a hash that ignores numbers and quoted text.",
        }))
    }

    /// Did this function's own log lines or spans appear in a run?
    pub fn function(&self, target: &str, which: &str) -> Result<Value> {
        let run = self.find(which)?;
        let target = target.trim();
        let name = target.split('/').next().unwrap_or(target);
        let found = self.rows(
            "SELECT s.unit, f.name, f.line, f.direct, f.on_failure, f.unsearchable FROM run_sources_v1 s JOIN run_functions_v1 f ON f.unit_sha256=s.unit_sha256
             WHERE s.source_sha256=?1 AND (f.name=?2 OR substr(f.name,-length(?2)-1)='.'||?2) ORDER BY f.name<>?2, s.unit, f.line",
            params![run.source, name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, i64>(5)?)))?;
        if name.is_empty() || found.is_empty() {
            return Err(format!("no function '{target}' in the source of run {}", run.run_id));
        }
        let messages = self.messages(run.seq)?;
        let mut rows = Vec::new();
        for (unit, function, line, direct, on_failure, unsearchable) in found.iter().take(50) {
            let here = |v: &Value| v["unit"] == json!(unit) && v["function"] == json!(function);
            // A location in a stack trace places the function too.
            let mine: Vec<&Message> = messages.iter().filter(|m| here(&m.json)).collect();
            let maybe = messages.iter().any(|m| m.json["candidates"].as_array().is_some_and(|c| c.iter().any(here)));
            let spans: (i64, Option<i64>) = self.conn.query_row("SELECT count(*), min(ended_ms) FROM run_spans_v1 WHERE seq=?1 AND unit=?2 AND fn_name=?3", params![run.seq, unit, function], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
            let count: i64 = mine.iter().map(|m| m.count).sum();
            let first = mine.iter().filter_map(|m| m.json["first_ms"].as_i64()).chain(spans.1).min();
            let (answer, why) = if count + spans.0 > 0 {
                ("seen", String::new())
            } else if maybe {
                ("cant_tell", "a line in this run fits this function and others equally well".into())
            } else if *direct == 0 && *on_failure == 0 && *unsearchable == 0 {
                ("cant_tell", "it has no log lines or spans of its own".into())
            } else if *direct == 0 && *unsearchable == 0 {
                ("cant_tell", "it only prints when it fails".into())
            } else if *direct == 0 {
                ("cant_tell", "its log lines have no fixed text to recognise".into())
            } else if run.dropped > 0 || !run.ended {
                ("cant_tell", "the record of this run is incomplete".into())
            } else {
                ("not_seen", "none of its log lines appeared; this does not prove it never ran".into())
            };
            rows.push(json!({"unit": unit, "function": function, "line": line, "answer": answer, "why": why,
                "log_lines": count, "spans": spans.0, "first_ms": first,
                "messages": mine.iter().take(20).map(|m| &m.json).collect::<Vec<_>>()}));
        }
        Ok(json!({"schema": "atto-index-run-function-v1", "run": run.json, "total": found.len(), "functions": rows}))
    }

    /// Drop the oldest runs beyond the limits. The newest success of each
    /// command outlives the count limit, because comparisons need it.
    pub(crate) fn prune(&mut self, keep: i64, max_bytes: i64, current: i64) -> Result<usize> {
        let mut dropped = self.conn.execute(&format!(
            "DELETE FROM runs_v1 WHERE seq<>?1 AND seq NOT IN (SELECT seq FROM runs_v1 ORDER BY seq DESC LIMIT ?2)
             AND seq NOT IN (SELECT max(seq) FROM runs_v1 WHERE {GOOD} GROUP BY command_hash)"), params![current, keep]).map_err(err)?;
        self.sweep()?;
        while self.size()? > max_bytes {
            let n = self.conn.execute("DELETE FROM runs_v1 WHERE seq=(SELECT min(seq) FROM runs_v1 WHERE seq<>?1)", [current]).map_err(err)?;
            if n == 0 {
                break;
            }
            dropped += n;
            self.sweep()?;
        }
        Ok(dropped)
    }

    fn size(&self) -> Result<i64> {
        self.conn.query_row("SELECT (SELECT * FROM pragma_page_count) * (SELECT * FROM pragma_page_size)", [], |r| r.get(0)).map_err(err)
    }

    fn sweep(&self) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM run_sources_v1 WHERE source_sha256 NOT IN (SELECT source_sha256 FROM runs_v1);
             DELETE FROM run_functions_v1 WHERE unit_sha256 NOT IN (SELECT unit_sha256 FROM run_sources_v1);
             DELETE FROM run_scanned_v1 WHERE unit_sha256 NOT IN (SELECT unit_sha256 FROM run_sources_v1);").map_err(err)?;
        // Each step frees one page.
        let mut st = self.conn.prepare("PRAGMA incremental_vacuum").map_err(err)?;
        let mut rows = st.query([]).map_err(err)?;
        while rows.next().map_err(err)?.is_some() {}
        Ok(())
    }
}

const GOOD: &str = "status='finished' AND exit_code=0";
const HEADER: &str = "SELECT seq, run_id, label, program, arguments, command_hash, commit_sha, dirty, source_sha256, source_changed, index_generation, status, started_unix_ms, updated_unix_ms, duration_ms, exit_code, signal, lines, matched, metrics, dropped FROM runs_v1";

fn header(r: &Row<'_>) -> rusqlite::Result<Header> {
    let status: String = r.get(11)?;
    let exit: Option<i64> = r.get(15)?;
    let updated: i64 = r.get(13)?;
    let ended = status != "running";
    let good = status == "finished" && exit == Some(0);
    let outcome = match (status.as_str(), good) {
        ("running", _) if now_ms() - updated > STALE_MS => "stopped before its ending was recorded",
        ("running", _) => "running",
        ("signalled", _) => "killed by a signal",
        (_, true) => "passed",
        _ => "failed",
    };
    let arguments: String = r.get(4)?;
    let (run_id, source, command_hash): (String, String, String) = (r.get(1)?, r.get(8)?, r.get(5)?);
    let dropped: i64 = r.get(20)?;
    let json = json!({
        "run_id": run_id, "label": r.get::<_, Option<String>>(2)?, "outcome": outcome,
        "exit_code": exit, "signal": r.get::<_, Option<i64>>(16)?,
        "program": r.get::<_, String>(3)?, "arguments": serde_json::from_str::<Value>(&arguments).unwrap_or(Value::Null),
        "started_unix_ms": r.get::<_, i64>(12)?, "duration_ms": r.get::<_, Option<i64>>(14)?,
        "commit": r.get::<_, Option<String>>(6)?, "uncommitted_changes": r.get::<_, Option<bool>>(7)?,
        "source_sha256": source, "source_changed_during_run": r.get::<_, bool>(9)?,
        "index_generation": r.get::<_, Option<i64>>(10)?,
        "lines": r.get::<_, i64>(17)?, "lines_matched_to_source": r.get::<_, i64>(18)?,
        "metric_records": r.get::<_, i64>(19)?, "records_dropped": dropped,
    });
    Ok(Header { seq: r.get(0)?, run_id, command_hash, source, good, ended, dropped, json })
}

fn succeeded(outcome: &str) -> bool {
    !matches!(outcome, "error" | "err" | "failed" | "failure" | "timeout" | "cancelled" | "canceled" | "panic")
}

/// Create an owner-only file, leaving an existing one alone.
pub(crate) fn private_file(path: &Path) -> Result<bool> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The three run queries, as named in MCP and AQL.
pub fn query(path: &Path, tool: &str, args: &Value) -> Result<Value> {
    let get = |name: &str| args.get(name).and_then(Value::as_str);
    let limit = |default: usize| args.get("limit").and_then(Value::as_u64).map_or(default, |n| n as usize);
    let runs = Runs::open_readonly(path)?;
    match tool {
        "atto_index_runs" => match get("run") {
            Some(which) => runs.show(which, limit(50)),
            None => runs.list(limit(20)),
        },
        "atto_index_run_diff" => runs.diff(get("before"), get("after").unwrap_or("latest"), limit(50)),
        "atto_index_run_function" => runs.function(get("target").ok_or("target is required")?, get("run").unwrap_or("latest")),
        _ => Err("unknown run query".into()),
    }
}
