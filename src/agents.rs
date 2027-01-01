//! Which AI agents are connected to this index, and if asked, which ones were.
//!
//! Each `atto-index serve --mcp` process records one session in
//! `agents.sqlite` beside the static index, never inside it. The session is
//! deleted when it ends, unless the operator chose `AgentLog::History`. Only
//! the client's name and version and the name, time, outcome and size of each
//! tool call are stored: no arguments, results or error messages. See
//! `docs/CONSOLE.md`.
//!
//! Recording must never break or slow an MCP session, so a thread of its own
//! does all the writing and every failure is reported once and then ignored.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};

use crate::runs::{now_ms, private_file};
use crate::{err, Result};

const SCHEMA: &str = include_str!("../schema/agents_v1.sql");
const VERSION: i64 = 1;
pub const MAX_SESSIONS: i64 = 200;
pub const MAX_CALLS: i64 = 200;
pub const KEEP_MS: i64 = 14 * 24 * 60 * 60 * 1000;
const HEARTBEAT: Duration = Duration::from_secs(5);
/// Six missed heartbeats.
pub const STALE_MS: i64 = 30_000;
/// A session that asked nothing for this long is idle.
pub const IDLE_MS: i64 = 2 * 60 * 1000;
/// How long the console waits for a busy registry.
const WAIT: Duration = Duration::from_millis(250);
const RETRY: Duration = Duration::from_secs(10);
const LISTED_CALLS: usize = 20;

/// `agents.sqlite` for `static.sqlite`, `NAME.agents.sqlite` for `NAME.sqlite`,
/// so two indexes in one folder do not share a registry.
pub fn path_beside(static_db: &Path) -> PathBuf {
    match static_db.file_stem().and_then(|s| s.to_str()) {
        Some("static") | None => static_db.with_file_name("agents.sqlite"),
        Some(stem) => static_db.with_file_name(format!("{stem}.agents.sqlite")),
    }
}

/// The registry of one index: the file named by `ATTO_INDEX_SESSIONS_DB`, which
/// has to be the same for the console and its MCP servers, or else `path_beside`.
pub fn registry_path(static_db: &Path) -> Result<PathBuf> {
    match std::env::var_os("ATTO_INDEX_SESSIONS_DB").map(PathBuf::from) {
        None => Ok(path_beside(static_db)),
        Some(p)
            if p.canonicalize()
                .is_ok_and(|p| static_db.canonicalize().is_ok_and(|s| s == p)) =>
        {
            Err("ATTO_INDEX_SESSIONS_DB must not be the index itself".into())
        }
        Some(p) if p.is_absolute() && p.extension().is_some_and(|e| e == "sqlite") => Ok(p),
        Some(_) => {
            Err("ATTO_INDEX_SESSIONS_DB must be an absolute path that ends in .sqlite".into())
        }
    }
}

/// `bytes` random bytes from the operating system, in hexadecimal.
pub fn random_hex(bytes: usize) -> Result<String> {
    use std::io::Read;
    let mut raw = vec![0u8; bytes];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut raw))
        .map_err(|e| format!("no random source: {e}"))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

fn session_id() -> String {
    random_hex(16).unwrap_or_else(|_| {
        // Only has to be unique: the identifier grants nothing.
        use std::hash::BuildHasher;
        let half = || {
            std::collections::hash_map::RandomState::new().hash_one((std::process::id(), now_ms()))
        };
        format!("{:016x}{:016x}", half(), half())
    })
}

/// A name from outside as one short line. Control, bidirectional and
/// zero-width characters could make one client look like another.
fn clean(text: &str, max: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let mut chars = text.trim().chars();
    let mut out: String = chars
        .by_ref()
        .take(max)
        .map(|c| if hidden(c) { '\u{fffd}' } else { c })
        .collect();
    if chars.next().is_some() {
        out.pop();
        out.push('…');
    }
    out
}

/// Whether a process with this number exists. True when that cannot be asked:
/// the heartbeat still decides.
#[cfg(unix)]
fn pid_alive(pid: i64) -> bool {
    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 0) else {
        return false;
    };
    // SAFETY: signal 0 delivers nothing and only checks that `pid` exists.
    let found = unsafe { kill(pid, 0) } == 0;
    found || std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied
}
#[cfg(not(unix))]
fn pid_alive(_: i64) -> bool {
    true
}

/// What one MCP server records about its session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentLog {
    Off,
    /// The session while it is connected. Nothing about it stays behind.
    #[default]
    Live,
    /// The session and its calls, for `KEEP_MS` after it ends.
    History,
}

/// What a client said about itself, and what the operator allowed it.
struct Client {
    name: String,
    version: String,
    protocol: String,
    auto_refresh: bool,
    allow_pr: bool,
}

struct Call {
    ordinal: i64,
    tool: String,
    started_ms: i64,
    duration_ms: i64,
    ok: bool,
    reply_bytes: i64,
}

/// The session as its own process knows it. The row is rewritten from this, so
/// a busy or late registry loses nothing but old calls.
struct Session {
    id: String,
    client: Client,
    keep: bool,
    started_ms: i64,
    last_request_ms: i64,
    ended: Option<(i64, &'static str)>,
    calls: i64,
    errors: i64,
    slowest_ms: i64,
    reply_bytes: i64,
    unsaved: VecDeque<Call>,
}

pub struct Registry {
    conn: Connection,
}

/// Changing the journal mode ignores the busy timeout, and several agents often
/// start at the same moment.
fn enable_wal(conn: &Connection) -> Result<()> {
    for _ in 0..40 {
        if conn
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0))
            .is_ok()
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
        .map_err(err)
}

/// Whether the file holds a registry. False for a new or otherwise used file.
fn check_version(conn: &Connection) -> Result<bool> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    match version {
        VERSION => Ok(true),
        0 => Ok(false),
        _ => Err("it was written by another version of atto-index".into()),
    }
}

impl Registry {
    /// Open for writing, creating an owner-only file. The folder must exist.
    pub fn open(path: &Path) -> Result<Registry> {
        private_file(path)?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(err)?;
        conn.busy_timeout(Duration::from_millis(250)).map_err(err)?;
        let current = check_version(&conn)?;
        conn.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON;",
        )
        .map_err(err)?;
        enable_wal(&conn)?;
        if !current {
            conn.execute_batch(&format!(
                "BEGIN IMMEDIATE; {SCHEMA} PRAGMA user_version={VERSION}; COMMIT;"
            ))
            .map_err(err)?;
        }
        Ok(Registry { conn })
    }

    /// None when nothing has been recorded in this file.
    fn open_readonly(path: &Path, busy: Duration) -> Result<Option<Registry>> {
        if !path.exists() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(err)?;
        conn.busy_timeout(busy).map_err(err)?;
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")
            .map_err(err)?;
        Ok(check_version(&conn)?.then_some(Registry { conn }))
    }

    fn save(&mut self, s: &mut Session) -> Result<()> {
        if s.ended.is_some() && !s.keep {
            return self.forget(&s.id);
        }
        let now = now_ms();
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let (ended, reason) = s
            .ended
            .map_or((None, None), |(at, why)| (Some(at), Some(why)));
        let seq: i64 = tx
            .query_row(
                "INSERT INTO agent_sessions_v1(session_id,pid,client_name,client_version,protocol,auto_refresh,allow_pr,keep,started_ms,last_seen_ms,last_request_ms,ended_ms,end_reason,calls,errors,slowest_ms,reply_bytes)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
                 ON CONFLICT(session_id) DO UPDATE SET last_seen_ms=excluded.last_seen_ms, last_request_ms=excluded.last_request_ms,
                   ended_ms=excluded.ended_ms, end_reason=excluded.end_reason, calls=excluded.calls, errors=excluded.errors,
                   slowest_ms=excluded.slowest_ms, reply_bytes=excluded.reply_bytes
                 RETURNING seq",
                params![
                    s.id, std::process::id(), clean(&s.client.name, 80), clean(&s.client.version, 40), clean(&s.client.protocol, 40),
                    s.client.auto_refresh, s.client.allow_pr, s.keep, s.started_ms, now, s.last_request_ms, ended, reason,
                    s.calls, s.errors, s.slowest_ms, s.reply_bytes
                ],
                |r| r.get(0),
            )
            .map_err(err)?;
        for c in &s.unsaved {
            tx.prepare_cached("INSERT OR REPLACE INTO agent_calls_v1 VALUES(?1,?2,?3,?4,?5,?6,?7)")
                .and_then(|mut st| {
                    st.execute(params![
                        seq,
                        c.ordinal,
                        clean(&c.tool, 80),
                        c.started_ms,
                        c.duration_ms,
                        c.ok,
                        c.reply_bytes
                    ])
                })
                .map_err(err)?;
        }
        if !s.unsaved.is_empty() {
            tx.execute(
                "DELETE FROM agent_calls_v1 WHERE seq=?1 AND ordinal<=?2",
                params![seq, s.calls - MAX_CALLS],
            )
            .map_err(err)?;
        }
        prune(&tx, now)?;
        tx.commit().map_err(err)?;
        s.unsaved.clear();
        Ok(())
    }

    /// Delete a session and, through the foreign key, its calls.
    fn forget(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM agent_sessions_v1 WHERE session_id=?1", [id])
            .map_err(err)?;
        // The log still holds the deleted rows. Someone reading at this moment
        // can prevent this; then a later checkpoint overwrites them.
        let _ = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        Ok(())
    }

    /// Ask a session to stop. It does so at its next request.
    pub fn revoke(path: &Path, id: &str) -> Result<Revoked> {
        if Registry::open_readonly(path, WAIT)?.is_none() {
            return Ok(Revoked::Unknown);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(err)?;
        conn.busy_timeout(Duration::from_secs(2)).map_err(err)?;
        conn.execute_batch("PRAGMA trusted_schema=OFF;")
            .map_err(err)?;
        let row: Option<(i64, Option<i64>, i64)> = conn
            .query_row(
                "SELECT pid, ended_ms, last_seen_ms FROM agent_sessions_v1 WHERE session_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(err)?;
        let Some((pid, ended, seen)) = row else {
            return Ok(Revoked::Unknown);
        };
        if ended.is_some() || now_ms() - seen > STALE_MS || !pid_alive(pid) {
            return Ok(Revoked::Gone);
        }
        conn.execute(
            "UPDATE agent_sessions_v1 SET revoked_ms=coalesce(revoked_ms,?2) WHERE session_id=?1",
            params![id, now_ms()],
        )
        .map_err(err)?;
        Ok(Revoked::Asked)
    }

    fn is_revoked(&self, id: &str) -> Result<bool> {
        self.conn
            .prepare_cached(
                "SELECT revoked_ms IS NOT NULL FROM agent_sessions_v1 WHERE session_id=?1",
            )
            .and_then(|mut st| st.query_row([id], |r| r.get(0)).optional())
            .map(|found| found.unwrap_or(false))
            .map_err(err)
    }

    /// Sessions, live ones first and then newest first, with their latest calls.
    /// One that crashed without a history is left out until `prune` deletes it.
    fn list(&self, limit: usize) -> Result<Value> {
        let now = now_ms();
        let total: i64 = self
            .conn
            .query_row("SELECT count(*) FROM agent_sessions_v1", [], |r| r.get(0))
            .map_err(err)?;
        let mut st = self.conn.prepare(
            "SELECT seq,session_id,pid,client_name,client_version,protocol,auto_refresh,allow_pr,started_ms,last_seen_ms,last_request_ms,ended_ms,end_reason,revoked_ms,calls,errors,slowest_ms,reply_bytes,keep
             FROM agent_sessions_v1 ORDER BY ended_ms IS NOT NULL, last_seen_ms DESC, seq DESC LIMIT ?1",
        ).map_err(err)?;
        let rows = st
            .query_map([limit.clamp(1, MAX_SESSIONS as usize) as i64], |r| {
                let (pid, seen, asked): (i64, i64, i64) = (r.get(2)?, r.get(9)?, r.get(10)?);
                let ended: Option<i64> = r.get(11)?;
                let fresh = now - seen <= STALE_MS;
                let live = ended.is_none() && fresh && pid_alive(pid);
                let state = match live {
                    true if now - asked <= IDLE_MS => "connected",
                    true => "idle",
                    false => "gone",
                };
                let gone = match (live, r.get::<_, Option<String>>(12)?) {
                    (true, _) => None,
                    (false, Some(reason)) => Some(reason),
                    (false, None) if fresh => Some("process_ended".into()),
                    (false, None) => Some("no_heartbeat".into()),
                };
                let shown = live || r.get::<_, bool>(18)?;
                Ok((r.get::<_, i64>(0)?, shown, json!({
                    "id": r.get::<_, String>(1)?, "pid": pid, "state": state, "gone_reason": gone,
                    "client": r.get::<_, String>(3)?, "version": r.get::<_, String>(4)?, "protocol": r.get::<_, String>(5)?,
                    "auto_refresh": r.get::<_, bool>(6)?, "pr_analysis": r.get::<_, bool>(7)?,
                    "started_ms": r.get::<_, i64>(8)?, "last_seen_ms": seen, "age_seconds": (now - seen).max(0) / 1000, "last_request_ms": asked, "ended_ms": ended,
                    "disconnect_requested": r.get::<_, Option<i64>>(13)?.is_some(),
                    "calls": r.get::<_, i64>(14)?, "errors": r.get::<_, i64>(15)?,
                    "slowest_ms": r.get::<_, i64>(16)?, "reply_bytes": r.get::<_, i64>(17)?,
                })))
            })
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        let mut sessions = Vec::new();
        let mut calls = self.conn.prepare(
            "SELECT tool,started_ms,duration_ms,ok,reply_bytes,ordinal FROM agent_calls_v1 WHERE seq=?1 ORDER BY ordinal DESC LIMIT ?2",
        ).map_err(err)?;
        let hidden = rows.iter().filter(|(_, shown, _)| !shown).count() as i64;
        for (seq, _, mut session) in rows.into_iter().filter(|(_, shown, _)| *shown) {
            let recent = calls
                .query_map(params![seq, MAX_CALLS], |r| {
                    Ok((r.get::<_, i64>(2)?, json!({"tool": r.get::<_, String>(0)?, "started_ms": r.get::<_, i64>(1)?, "duration_ms": r.get::<_, i64>(2)?,
                        "ok": r.get::<_, bool>(3)?, "reply_bytes": r.get::<_, i64>(4)?, "number": r.get::<_, i64>(5)?})))
                })
                .map_err(err)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(err)?;
            let mut times: Vec<i64> = recent.iter().map(|c| c.0).collect();
            times.sort_unstable();
            session["median_ms"] = json!(times.get(times.len() / 2));
            session["median_of"] = json!(times.len());
            session["recent_calls"] = recent.into_iter().take(LISTED_CALLS).map(|c| c.1).collect();
            sessions.push(session);
        }
        // The database sorts by heartbeat; only now is it known who is alive.
        sessions.sort_by_key(|s| s["state"] == "gone");
        Ok(answer(now, total - hidden, sessions))
    }
}

/// What `atto-index serve` shows about the agents of one registry.
pub fn list(path: &Path, limit: usize) -> Result<Value> {
    match Registry::open_readonly(path, WAIT)? {
        Some(registry) => registry.list(limit),
        None => Ok(answer(now_ms(), 0, Vec::new())),
    }
}

fn answer(now: i64, total: i64, sessions: Vec<Value>) -> Value {
    let live = sessions.iter().filter(|s| s["state"] != "gone").count();
    json!({"server": "atto-index", "version": env!("CARGO_PKG_VERSION"), "transport": "stdio",
        "now_ms": now, "live": live, "total": total, "sessions": sessions})
}

#[derive(Debug, PartialEq, Eq)]
pub enum Revoked {
    Asked,
    Gone,
    Unknown,
}

/// Sessions that crashed without a history, old ones, and the oldest beyond the
/// limit. Live ones are kept.
fn prune(conn: &Connection, now: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM agent_sessions_v1 WHERE (ended_ms IS NOT NULL OR last_seen_ms<?1) AND (keep=0 OR last_seen_ms<?2 OR seq NOT IN (SELECT seq FROM agent_sessions_v1 ORDER BY seq DESC LIMIT ?3))",
        params![now - STALE_MS, now - KEEP_MS, MAX_SESSIONS],
    )
    .map(|_| ())
    .map_err(err)
}

enum Event {
    Request(i64),
    Call(Call),
    End(&'static str),
}

/// The recording side of one MCP session. Dropping it ends the session.
pub struct Recorder {
    id: String,
    path: PathBuf,
    events: Option<SyncSender<Event>>,
    saved: Receiver<()>,
    revoked: Arc<AtomicBool>,
    reader: RefCell<Option<Registry>>,
    calls: i64,
}

impl Recorder {
    /// `params` are those of `initialize`. None when there is nothing to record
    /// or nowhere to record it.
    pub fn start(
        mode: AgentLog,
        static_db: &Path,
        params: &Value,
        auto_refresh: bool,
        allow_pr: bool,
        started_ms: i64,
    ) -> Option<Recorder> {
        if mode == AgentLog::Off {
            return None;
        }
        let path = match registry_path(static_db) {
            Ok(path) => path,
            Err(e) => {
                warn(static_db, &e);
                return None;
            }
        };
        let said = |at: &str| {
            params
                .pointer(at)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let client = Client {
            name: said("/clientInfo/name"),
            version: said("/clientInfo/version"),
            protocol: said("/protocolVersion"),
            auto_refresh,
            allow_pr,
        };
        let id = session_id();
        let (events, inbox) = std::sync::mpsc::sync_channel(256);
        let (done, saved) = std::sync::mpsc::sync_channel(1);
        let revoked = Arc::new(AtomicBool::new(false));
        let session = Session {
            id: id.clone(),
            client,
            keep: mode == AgentLog::History,
            started_ms,
            last_request_ms: now_ms(),
            ended: None,
            calls: 0,
            errors: 0,
            slowest_ms: 0,
            reply_bytes: 0,
            unsaved: VecDeque::new(),
        };
        let (file, flag) = (path.clone(), revoked.clone());
        let worker = std::thread::Builder::new()
            .name("agent-registry".into())
            .spawn(move || {
                record(&file, session, &inbox, &flag);
                let _ = done.send(());
            });
        if let Err(e) = worker {
            warn(&path, &err(e));
        }
        Some(Recorder {
            id,
            path,
            events: Some(events),
            saved,
            revoked,
            reader: RefCell::new(None),
            calls: 0,
        })
    }

    /// Whether the console asked this session to stop. Called before every
    /// request, so it never waits: an unreadable registry means "no".
    pub fn revoked(&self) -> bool {
        if self.revoked.load(Ordering::Relaxed) {
            return true;
        }
        let mut reader = self.reader.borrow_mut();
        if reader.is_none() {
            *reader = Registry::open_readonly(&self.path, Duration::ZERO)
                .ok()
                .flatten();
        }
        match reader.as_ref().map(|r| r.is_revoked(&self.id)) {
            Some(Ok(true)) => {
                self.revoked.store(true, Ordering::Relaxed);
                true
            }
            Some(Err(_)) => {
                *reader = None;
                false
            }
            _ => false,
        }
    }

    // A full queue means the registry is stuck; dropping is better than waiting.
    fn send(&self, event: Event) {
        if let Some(events) = &self.events {
            let _ = events.try_send(event);
        }
    }

    pub fn request(&self) {
        self.send(Event::Request(now_ms()));
    }

    pub fn call(
        &mut self,
        tool: &str,
        started_ms: i64,
        took: Duration,
        ok: bool,
        reply_bytes: usize,
    ) {
        self.calls += 1;
        self.send(Event::Call(Call {
            ordinal: self.calls,
            tool: tool.into(),
            started_ms,
            ok,
            duration_ms: i64::try_from(took.as_millis()).unwrap_or(i64::MAX),
            reply_bytes: i64::try_from(reply_bytes).unwrap_or(i64::MAX),
        }));
    }

    pub fn end(self, reason: &'static str) {
        self.send(Event::End(reason));
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.events = None;
        // Long enough to save the end, short enough not to hold up an exit.
        let _ = self.saved.recv_timeout(Duration::from_millis(500));
    }
}

fn warn(path: &Path, message: &str) {
    // Not `eprintln!`, which panics when nobody reads the other end.
    let _ = writeln!(std::io::stderr(), "atto-index: this session is not shown in the console: {}: {message}. Queries are not affected.", path.display());
}

fn record(path: &Path, mut session: Session, inbox: &Receiver<Event>, revoked: &AtomicBool) {
    let mut registry: Option<Registry> = None;
    let mut retry = Instant::now();
    let mut warned = false;
    while session.ended.is_none() {
        // Never creates the index folder: there may be no index to attach to.
        if Instant::now() >= retry
            && path
                .parent()
                .is_some_and(|d| d.as_os_str().is_empty() || d.is_dir())
        {
            if let Err(e) = save(&mut registry, path, &mut session, revoked) {
                registry = None;
                retry = Instant::now() + RETRY;
                if !std::mem::replace(&mut warned, true) {
                    warn(path, &e);
                }
            }
        }
        match inbox.recv_timeout(HEARTBEAT) {
            Ok(event) => {
                session.apply(event);
                while let Ok(event) = inbox.try_recv() {
                    session.apply(event);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => session.apply(Event::End("failed")),
        }
    }
    if registry.is_some() {
        let _ = save(&mut registry, path, &mut session, revoked);
    }
}

fn save(
    registry: &mut Option<Registry>,
    path: &Path,
    session: &mut Session,
    revoked: &AtomicBool,
) -> Result<()> {
    if registry.is_none() {
        *registry = Some(Registry::open(path)?);
    }
    let Some(open) = registry else { return Ok(()) };
    open.save(session)?;
    if open.is_revoked(&session.id)? {
        revoked.store(true, Ordering::Relaxed);
    }
    Ok(())
}

impl Session {
    fn apply(&mut self, event: Event) {
        match event {
            Event::Request(at) => self.last_request_ms = at,
            Event::Call(call) => {
                // The newest ordinal, not a count: a dropped event was still a call.
                self.calls = call.ordinal;
                self.errors += i64::from(!call.ok);
                self.slowest_ms = self.slowest_ms.max(call.duration_ms);
                self.reply_bytes = self.reply_bytes.saturating_add(call.reply_bytes);
                self.unsaved.push_back(call);
                if self.unsaved.len() > MAX_CALLS as usize {
                    self.unsaved.pop_front();
                }
            }
            Event::End(reason) => self.ended = self.ended.or(Some((now_ms(), reason))),
        }
    }
}
