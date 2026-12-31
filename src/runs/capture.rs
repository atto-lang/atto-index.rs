//! Run a command, pass its output through unchanged and record what it
//! logged. Nothing here listens on a network, and a recording problem never
//! changes what the command does or how it exits.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::hash::BuildHasher;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{now_ms, private_file, Runs, ERROR};
use crate::signals::{self, match_template, HOLE};
use crate::{err, Result};

const MAX_LINE: usize = 64 * 1024;
const MAX_MESSAGES: usize = 10_000;
const MAX_SPANS: usize = 50_000;
const KEEP_EACH: i64 = 5;
const TAIL: usize = 100;
/// How long to wait for output from programs the command left running.
const AFTER_EXIT: Duration = Duration::from_secs(2);

pub struct Options {
    /// Workspace whose `.atto` files are matched against the output.
    pub root: PathBuf,
    pub runs_db: PathBuf,
    /// Read only for its generation number; may be absent.
    pub static_db: PathBuf,
    pub run_id: Option<String>,
    pub label: Option<String>,
    /// Store the text of lines that match no statement.
    pub keep_text: bool,
    pub keep_runs: i64,
    pub max_bytes: i64,
}

pub struct Outcome {
    pub run_id: String,
    pub status: ExitStatus,
    /// Why the record is incomplete, if it is.
    pub problem: Option<String>,
    pub summary: String,
}

struct Statement {
    unit: String,
    function: String,
    line: i64,
    kind: &'static str,
    severity: Option<i64>,
    template: String,
}

/// Every statement in the source that can produce a recognisable line.
struct Statements {
    all: Vec<Statement>,
    /// Statements by the rarest three bytes of their longest fixed text.
    by_anchor: HashMap<[u8; 3], Vec<usize>>,
    unanchored: Vec<usize>,
    spans: HashMap<String, Vec<usize>>,
    units: HashSet<String>,
}

struct Source {
    sha256: String,
    units: BTreeMap<String, String>,
    scans: Vec<(String, signals::Scan)>,
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_source(root: &Path, scan: bool) -> Result<Source> {
    let mut source = Source { sha256: String::new(), units: BTreeMap::new(), scans: Vec::new() };
    let mut all = Sha256::new();
    for file in crate::update::scan(root)? {
        let bytes = std::fs::read(&file.abs).map_err(|e| format!("{}: {e}", file.rel))?;
        let digest = sha(&bytes);
        all.update(format!("{}\0{digest}\n", file.rel));
        if scan {
            source.scans.push((file.rel.clone(), signals::scan(&String::from_utf8_lossy(&bytes))));
        }
        source.units.insert(file.rel, digest);
    }
    source.sha256 = format!("{:x}", all.finalize());
    Ok(source)
}

fn printable(kind: &str) -> bool {
    matches!(kind, "log" | "raise" | "crash" | "error_value")
}

fn fixed(template: &str) -> usize {
    template.split(HOLE).map(|p| p.trim().chars().count()).sum()
}

impl Statements {
    fn new(source: &Source) -> Statements {
        let mut s = Statements { all: Vec::new(), by_anchor: HashMap::new(), unanchored: Vec::new(), spans: HashMap::new(),
            units: source.units.keys().cloned().collect() };
        for (unit, scan) in &source.scans {
            for site in &scan.sites {
                let Some(template) = &site.template else { continue };
                let span = site.kind == "span";
                if !(span && !template.contains(HOLE) || printable(site.kind) && fixed(template) >= 3) {
                    continue;
                }
                if span {
                    s.spans.entry(template.clone()).or_default().push(s.all.len());
                }
                s.all.push(Statement { unit: unit.clone(), function: site.function.clone(), line: site.line, kind: site.kind,
                    severity: site.severity.or_else(|| matches!(site.kind, "raise" | "crash" | "error_value").then_some(ERROR)),
                    template: template.clone() });
            }
        }
        let longest = |t: &Statement| -> Vec<[u8; 3]> {
            let text = t.template.trim_end_matches(['\n', '\r']);
            let part = text.split(HOLE).max_by_key(|p| p.len()).unwrap_or("");
            part.as_bytes().windows(3).map(|w| [w[0], w[1], w[2]]).collect()
        };
        let mut common: HashMap<[u8; 3], usize> = HashMap::new();
        for t in s.all.iter().filter(|t| t.kind != "span") {
            for w in longest(t) {
                *common.entry(w).or_default() += 1;
            }
        }
        for (i, t) in s.all.iter().enumerate().filter(|(_, t)| t.kind != "span") {
            match longest(t).into_iter().min_by_key(|w| (common[w], *w)) {
                Some(w) => s.by_anchor.entry(w).or_default().push(i),
                None => s.unanchored.push(i),
            }
        }
        s
    }

    /// The best-fitting statements for a line; more than one means unclear.
    fn best(&self, line: &str) -> (Vec<usize>, bool) {
        let mut tried: BTreeSet<usize> = self.unanchored.iter().copied().collect();
        for w in line.as_bytes().windows(3) {
            if let Some(list) = self.by_anchor.get(&[w[0], w[1], w[2]]) {
                tried.extend(list);
            }
        }
        let mut top = (false, 0);
        let mut best = Vec::new();
        for i in tried {
            let t = &self.all[i];
            let Some((chars, whole)) = match_template(&t.template, line) else { continue };
            let enough = if whole {
                // `<*> - <*>ms` fits too many lines to mean anything.
                chars >= 8 || !t.template.contains(HOLE) || (chars >= 4 && !t.template.starts_with(HOLE))
            } else {
                chars >= 8 && starts_a_word(&t.template, line)
            };
            if !enough || (whole, chars) < top {
                continue;
            }
            if (whole, chars) > top {
                top = (whole, chars);
                best.clear();
            }
            best.push(i);
        }
        (best, top.0)
    }

    /// `path/to/file.atto:12` in a line, when that file is in the workspace.
    fn location(&self, line: &str) -> Option<(String, i64)> {
        for (at, _) in line.match_indices(".atto:") {
            let end = at + ".atto".len();
            let digits: String = line[end + 1..].chars().take_while(char::is_ascii_digit).collect();
            let Ok(number) = digits.parse::<i64>() else { continue };
            let start = line[..at].rfind(|c: char| c.is_whitespace() || "\"'()[]<>=,".contains(c)).map_or(0, |i| {
                i + line[i..].chars().next().map_or(1, char::len_utf8)
            });
            let path = &line[start..end];
            // An absolute path ends with the workspace path.
            let mut rest = Some(path);
            while let Some(p) = rest {
                if self.units.contains(p) {
                    return Some((p.to_string(), number));
                }
                rest = p.split_once('/').map(|(_, r)| r);
            }
        }
        None
    }
}

/// "connected" is not part of "disconnected".
fn starts_a_word(template: &str, line: &str) -> bool {
    let first = template.split(HOLE).find(|p| !p.is_empty()).unwrap_or("");
    let joined = |at: usize| line[..at].chars().next_back().is_some_and(char::is_alphanumeric)
        && first.starts_with(char::is_alphanumeric);
    line.find(first).is_some_and(|at| !joined(at))
}

/// Secret that makes stored hashes useless without this workspace's key file.
struct Key(Vec<u8>);

impl Key {
    fn load(runs_db: &Path) -> Result<Key> {
        let path = runs_db.with_extension("key");
        if private_file(&path)? {
            // `RandomState` is seeded by the operating system.
            let seed = std::collections::hash_map::RandomState::new();
            let text: String = (0u64..4).map(|i| format!("{:016x}", seed.hash_one(i))).collect();
            std::fs::write(&path, text).map_err(err)?;
        }
        // Another run may have created the file a moment ago.
        for _ in 0..50 {
            let bytes = std::fs::read(&path).map_err(err)?;
            if bytes.len() == 64 {
                return Ok(Key(bytes));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(format!("{} is not a valid key file", path.display()))
    }

    /// HMAC-SHA-256, shortened to 128 bits.
    fn hash(&self, bytes: &[u8]) -> String {
        let pad = |x: u8| self.0.iter().map(|b| b ^ x).collect::<Vec<u8>>();
        let inner = Sha256::new().chain_update(pad(0x36)).chain_update(bytes).finalize();
        let mut hex = format!("{:x}", Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize());
        hex.truncate(32);
        hex
    }
}

/// Numbers, long hex words and quoted text vary between runs of the same code.
fn shape(line: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let flush = |word: &mut String, out: &mut String| {
        let hex = word.len() >= 8 && word.chars().all(|c| c.is_ascii_hexdigit());
        if hex {
            out.push('#');
        } else {
            for c in word.chars() {
                if !c.is_ascii_digit() {
                    out.push(c);
                } else if !out.ends_with('#') {
                    out.push('#');
                }
            }
        }
        word.clear();
    };
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c.is_alphanumeric() => word.push(c),
            None => {
                flush(&mut word, &mut out);
                // An apostrophe inside a word is not a quote.
                if c == '"' || (c == '\'' && !out.ends_with(char::is_alphanumeric)) {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    flush(&mut word, &mut out);
    out
}

/// Remove terminal colour and cursor sequences.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// A diagnostic code such as `E_PANIC:1`. Codes come from tools, not data.
fn code(line: &str) -> Option<String> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':')).find_map(|w| {
        let (name, number) = w.split_once(':').unwrap_or((w, ""));
        let rest = name.strip_prefix("E_")?;
        if rest.len() < 2 || rest.len() > 60 || !rest.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
            return None;
        }
        let short = !number.is_empty() && number.len() <= 4 && number.bytes().all(|b| b.is_ascii_digit());
        Some(if short { w.to_string() } else { name.to_string() })
    })
}

fn stated_severity(line: &str) -> Option<i64> {
    let crash = line.contains(" panicked at ") || ["Uncaught ", "Traceback (most recent", "Exception in thread"].iter().any(|p| line.starts_with(p));
    if crash {
        return Some(21);
    }
    signals::prefix_severity(line)
}

/// Text chosen by the program, kept only when it reads like a fixed name.
fn name_like(text: &str) -> bool {
    let digits = text.split(|c: char| !c.is_ascii_digit()).map(str::len).max().unwrap_or(0);
    !text.is_empty() && text.len() <= 64 && digits <= 3
        && text.chars().all(|c| c.is_ascii_alphanumeric() || " _.-/:".contains(c))
}

fn id_like(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))).map(str::to_string)
}

struct Message {
    id: i64,
    key: String,
    matched: &'static str,
    kind: Option<&'static str>,
    unit: Option<String>,
    function: Option<String>,
    line: Option<i64>,
    template: Option<String>,
    candidates: Option<String>,
    code: Option<String>,
    kept: Option<String>,
    stream: &'static str,
    severity: Option<i64>,
    count: i64,
    first: (i64, i64),
    last: (i64, i64),
    dirty: bool,
}

struct Event {
    ordinal: i64,
    message: i64,
    ms: i64,
    trace: Option<String>,
    span: Option<String>,
}

struct SpanRow {
    ordinal: i64,
    trace: Option<String>,
    id: Option<String>,
    parent: Option<String>,
    name: String,
    place: Option<(String, String, i64)>,
    ms: i64,
    ns: i64,
    outcome: String,
    http: Option<i64>,
}

struct Recorder {
    statements: Statements,
    key: Key,
    keep_text: bool,
    messages: Vec<Message>,
    by_key: HashMap<String, usize>,
    events: Vec<Event>,
    tail: VecDeque<Event>,
    spans: Vec<SpanRow>,
    saved_spans: usize,
    lines: i64,
    matched: i64,
    metrics: i64,
    dropped: i64,
}

impl Recorder {
    fn line(&mut self, stream: &'static str, raw: &str, ms: i64) {
        self.lines += 1;
        let text = plain(raw);
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        // Telemetry records are JSON Lines on standard output.
        if text.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(text) {
                if v["schema"].as_str().is_some_and(|s| s.ends_with("-otel.v1")) {
                    return self.telemetry(stream, &v, ms);
                }
            }
        }
        self.message(stream, text, None, None, None, ms);
    }

    fn telemetry(&mut self, stream: &'static str, v: &Value, ms: i64) {
        let trace = ["trace_id", "atto_trace_id", "ores_trace_id"].iter().find_map(|k| id_like(&v[*k]));
        match v["signal"].as_str() {
            Some("log") => {
                let severity = v["severity"].as_str().and_then(signals::severity);
                let body = v["body"].as_str().unwrap_or("").to_string();
                self.message(stream, body.trim_end(), severity, trace, id_like(&v["span_id"]), ms);
            }
            Some("metric") => self.metrics += 1,
            Some("span") => self.span(v, trace, ms),
            _ => self.dropped += 1,
        }
    }

    fn span(&mut self, v: &Value, trace: Option<String>, ms: i64) {
        if self.spans.len() >= MAX_SPANS {
            self.dropped += 1;
            return;
        }
        let name = v["name"].as_str().unwrap_or("");
        let sites = self.statements.spans.get(name).map(Vec::as_slice).unwrap_or(&[]);
        let place = match sites {
            [one] => {
                let s = &self.statements.all[*one];
                Some((s.unit.clone(), s.function.clone(), s.line))
            }
            _ => None,
        };
        let stored = if !sites.is_empty() || name_like(name) { name.to_string() } else { format!("#{}", self.key.hash(shape(name).as_bytes())) };
        let outcome = v["outcome"].as_str().filter(|o| name_like(o)).unwrap_or("other").to_string();
        self.spans.push(SpanRow {
            ordinal: self.lines, trace, id: id_like(&v["span_id"]), parent: id_like(&v["parent_span_id"]),
            name: stored, place, ms, ns: v["duration_ns"].as_i64().unwrap_or(0).max(0), outcome,
            http: v["http_status"].as_i64().filter(|s| *s > 0),
        });
    }

    fn message(&mut self, stream: &'static str, text: &str, stated: Option<i64>, trace: Option<String>, span: Option<String>, ms: i64) {
        let (best, whole) = self.statements.best(text);
        let place = |i: &usize| {
            let s = &self.statements.all[*i];
            (s.unit.as_str(), s.function.as_str(), s.kind, s.template.as_str())
        };
        let mut m = Message { id: 0, key: String::new(), matched: "none", kind: None, unit: None, function: None, line: None, template: None,
            candidates: None, code: None, kept: None, stream, severity: stated, count: 0, first: (self.lines, ms), last: (self.lines, ms), dirty: true };
        if let Some(first) = best.first() {
            self.matched += 1;
            let s = &self.statements.all[*first];
            let same = |f: &dyn Fn(&Statement) -> bool| best.iter().all(|i| f(&self.statements.all[*i]));
            m.severity = m.severity.or_else(|| same(&|x| x.severity == s.severity).then_some(s.severity).flatten()).or_else(|| stated_severity(text));
            m.kind = same(&|x| x.kind == s.kind).then_some(s.kind);
            m.unit = same(&|x| x.unit == s.unit).then(|| s.unit.clone());
            m.function = same(&|x| x.unit == s.unit && x.function == s.function).then(|| s.function.clone());
            m.template = same(&|x| x.template == s.template).then(|| s.template.clone());
            if best.len() == 1 {
                m.matched = if whole { "whole" } else { "part" };
                m.line = Some(s.line);
            } else {
                m.matched = "unclear";
                m.candidates = Some(json!(best.iter().take(10).map(|i| {
                    let s = &self.statements.all[*i];
                    json!({"unit": s.unit, "function": s.function, "line": s.line})
                }).collect::<Vec<_>>()).to_string());
            }
            // Line numbers are left out, so the key survives unrelated edits.
            let places: BTreeSet<_> = best.iter().map(place).collect();
            m.key = format!("source:{}", &sha(format!("{places:?}").as_bytes())[..32]);
        } else {
            let hash = self.key.hash(shape(text).as_bytes());
            m.severity = m.severity.or_else(|| stated_severity(text));
            m.code = code(text);
            m.key = format!("text:{hash}");
            if let Some((unit, line)) = self.statements.location(text) {
                self.matched += 1;
                m.matched = "location";
                m.key = format!("place:{unit}:{hash}");
                (m.unit, m.line) = (Some(unit), Some(line));
            }
            if self.keep_text {
                m.kept = Some(text.chars().take(500).collect());
            }
        }
        m.key = format!("{}:{}", m.key, m.severity.unwrap_or(0));
        let at = match self.by_key.get(&m.key) {
            Some(at) => *at,
            None if self.messages.len() >= MAX_MESSAGES => {
                self.dropped += 1;
                return;
            }
            None => {
                m.id = self.messages.len() as i64;
                self.by_key.insert(m.key.clone(), self.messages.len());
                self.messages.push(m);
                self.messages.len() - 1
            }
        };
        let m = &mut self.messages[at];
        m.count += 1;
        m.last = (self.lines, ms);
        m.dirty = true;
        let event = Event { ordinal: self.lines, message: m.id, ms, trace, span };
        if m.count <= KEEP_EACH {
            self.events.push(event);
        } else {
            self.tail.push_back(event);
            if self.tail.len() > TAIL {
                self.tail.pop_front();
            }
        }
    }

    fn save(&mut self, runs: &mut Runs, seq: i64) -> Result<()> {
        let tx = runs.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        {
            let mut put = tx.prepare_cached("INSERT INTO run_messages_v1(seq,id,message_key,matched,kind,unit,fn_name,line,template,candidates,code,kept_text,stream,severity,count,first_ordinal,last_ordinal,first_ms,last_ms)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)
                ON CONFLICT(seq,id) DO UPDATE SET count=excluded.count, last_ordinal=excluded.last_ordinal, last_ms=excluded.last_ms").map_err(err)?;
            for m in self.messages.iter().filter(|m| m.dirty) {
                put.execute(params![seq, m.id, m.key, m.matched, m.kind, m.unit, m.function, m.line, m.template, m.candidates, m.code, m.kept,
                    m.stream, m.severity, m.count, m.first.0, m.last.0, m.first.1, m.last.1]).map_err(err)?;
            }
            tx.execute("DELETE FROM run_events_v1 WHERE seq=?1 AND tail=1", [seq]).map_err(err)?;
            let mut put = tx.prepare_cached("INSERT INTO run_events_v1(seq,ordinal,message_id,at_ms,trace_id,span_id,tail) VALUES(?1,?2,?3,?4,?5,?6,?7)").map_err(err)?;
            for (e, tail) in self.events.iter().map(|e| (e, 0)).chain(self.tail.iter().map(|e| (e, 1))) {
                put.execute(params![seq, e.ordinal, e.message, e.ms, e.trace, e.span, tail]).map_err(err)?;
            }
            let mut put = tx.prepare_cached("INSERT INTO run_spans_v1(seq,ordinal,trace_id,span_id,parent_id,name,unit,fn_name,line,ended_ms,duration_ns,outcome,http_status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)").map_err(err)?;
            for s in &self.spans[self.saved_spans..] {
                let (unit, function, line) = match &s.place {
                    Some((u, f, l)) => (Some(u), Some(f), Some(l)),
                    None => (None, None, None),
                };
                put.execute(params![seq, s.ordinal, s.trace, s.id, s.parent, s.name, unit, function, line, s.ms, s.ns, s.outcome, s.http]).map_err(err)?;
            }
        }
        tx.execute("UPDATE runs_v1 SET updated_unix_ms=?2, lines=?3, matched=?4, metrics=?5, dropped=?6 WHERE seq=?1",
            params![seq, now_ms(), self.lines, self.matched, self.metrics, self.dropped]).map_err(err)?;
        tx.commit().map_err(err)?;
        // Forget only what is safely stored, so a failed save is retried whole.
        self.messages.iter_mut().for_each(|m| m.dirty = false);
        self.events.clear();
        self.saved_spans = self.spans.len();
        Ok(())
    }
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(root).args(["-c", "core.fsmonitor=false"]).args(args).env("GIT_OPTIONAL_LOCKS", "0");
    let out = crate::process::run_bounded(&mut cmd, Duration::from_secs(10), Some(4 * 1024 * 1024), 4096).ok()?;
    (out.code == Some(0)).then(|| out.stdout_string().ok()).flatten()
}

/// Flag names and workspace files stay readable; every other value is hidden.
fn arguments(args: &[OsString], source: &Source) -> Vec<String> {
    args.iter().map(|a| {
        let a = a.to_string_lossy();
        let flag = a.split_once('=').map_or(&*a, |(f, _)| f);
        let is_flag = flag.starts_with('-') && flag.len() <= 40 && !flag.bytes().any(|b| b.is_ascii_digit())
            && (flag.starts_with("--") || flag.len() == 2) && flag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if source.units.contains_key(a.trim_start_matches("./")) {
            a.into_owned()
        } else if is_flag {
            if a.contains('=') { format!("{flag}={HOLE}") } else { flag.to_string() }
        } else {
            HOLE.to_string()
        }
    }).collect()
}

fn start(runs: &mut Runs, o: &Options, command: &[OsString], source: &Source, key: &Key, run_id: &str) -> Result<i64> {
    let commit = git(&o.root, &["rev-parse", "--verify", "HEAD"]).map(|s| s.trim().to_string());
    let dirty = commit.as_ref().and_then(|_| git(&o.root, &["status", "--porcelain", "--untracked-files=no"])).map(|s| !s.trim().is_empty());
    let generation = rusqlite::Connection::open_with_flags(&o.static_db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
        .and_then(|c| c.query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='generation'", [], |r| r.get::<_, i64>(0)).optional().ok().flatten());
    let mut whole = Vec::new();
    for a in command {
        whole.extend_from_slice(a.as_encoded_bytes());
        whole.push(0);
    }
    let program = Path::new(&command[0]).file_name().unwrap_or(&command[0]).to_string_lossy().into_owned();
    let now = now_ms();
    let tx = runs.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    tx.execute("INSERT INTO runs_v1(run_id,label,program,arguments,command_hash,commit_sha,dirty,source_sha256,index_generation,status,started_unix_ms,updated_unix_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'running',?10,?10)",
        params![run_id, o.label, program, json!(arguments(&command[1..], source)).to_string(), key.hash(&whole), commit, dirty, source.sha256, generation, now])
        .map_err(|e| if e.to_string().contains("run_id") { format!("run '{run_id}' already exists") } else { err(e) })?;
    let seq = tx.last_insert_rowid();
    let mut settings: BTreeSet<&str> = BTreeSet::new();
    for (unit, scan) in &source.scans {
        let digest = &source.units[unit];
        tx.execute("INSERT OR IGNORE INTO run_sources_v1 VALUES(?1,?2,?3)", params![source.sha256, unit, digest]).map_err(err)?;
        settings.extend(scan.sites.iter().filter(|s| s.kind == "config" && s.name != "config.get")
            .filter_map(|s| s.template.as_deref()).filter(|t| !t.is_empty() && !t.contains(HOLE) && !t.contains(['=', '\0'])));
        if tx.execute("INSERT OR IGNORE INTO run_scanned_v1 VALUES(?1)", [digest]).map_err(err)? == 0 {
            continue;
        }
        let mut put = tx.prepare_cached("INSERT INTO run_functions_v1 VALUES(?1,?2,?3,?4,?5,?6)").map_err(err)?;
        for f in &scan.functions {
            let mine = |kinds: &[&str], clear: bool| scan.sites.iter().filter(|s| {
                let text = s.template.as_deref().unwrap_or("");
                let usable = if s.kind == "span" { !text.is_empty() && !text.contains(HOLE) } else { fixed(text) >= 3 };
                s.function == f.name && kinds.contains(&s.kind) && usable == clear
            }).count() as i64;
            put.execute(params![digest, f.name, f.line, mine(&["log", "span"], true), mine(&["raise", "crash", "error_value"], true), mine(&["log", "span"], false)]).map_err(err)?;
        }
    }
    for name in settings {
        let value = std::env::var_os(name).map(|v| key.hash(v.as_encoded_bytes()));
        tx.execute("INSERT INTO run_settings_v1 VALUES(?1,?2,?3)", params![seq, name, value]).map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(seq)
}

type Line = (&'static str, Vec<u8>);

/// Copy a stream through untouched, handing each line on for recording.
fn pass_through(from: impl Read + Send + 'static, mut to: impl Write + Send + 'static, name: &'static str, lines: mpsc::SyncSender<Line>) {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        let mut open = true;
        loop {
            let n = match from.fill_buf() {
                Ok([]) => break,
                Ok(bytes) => {
                    // A closed reader (`| head`) must not stop the recording.
                    open = open && to.write_all(bytes).and_then(|()| to.flush()).is_ok();
                    for part in bytes.split_inclusive(|b| *b == b'\n') {
                        let room = MAX_LINE.saturating_sub(line.len());
                        line.extend_from_slice(&part[..part.len().min(room)]);
                        if part.ends_with(b"\n") {
                            let _ = lines.send((name, std::mem::take(&mut line)));
                        }
                    }
                    bytes.len()
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => 0,
                Err(_) => break,
            };
            from.consume(n);
        }
        if !line.is_empty() {
            let _ = lines.send((name, line));
        }
    });
}

/// An error means the command was not started.
pub fn run(o: &Options, command: &[OsString]) -> Result<Outcome> {
    let program = command.first().ok_or("no command to run")?;
    let run_id = match &o.run_id {
        Some(id) if id_like(&json!(id)).is_some() && !["latest", "last-good", "last-failed"].contains(&id.as_str()) => id.clone(),
        Some(_) => return Err("a run ID may use letters, digits, '-', '_', '.' and ':'".into()),
        None => {
            let unique = std::collections::hash_map::RandomState::new().hash_one(std::process::id());
            format!("run-{}-{:08x}", now_ms(), unique as u32)
        }
    };
    let source = read_source(&o.root, true)?;
    let mut runs = Runs::open(&o.runs_db)?;
    let key = Key::load(&o.runs_db)?;
    let seq = start(&mut runs, o, command, &source, &key, &run_id)?;
    let began = Instant::now();
    let spawned = Command::new(program).args(&command[1..]).env("ATTO_RUN_ID", &run_id)
        .stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            runs.conn.execute("DELETE FROM runs_v1 WHERE seq=?1", [seq]).map_err(err)?;
            return Err(format!("cannot start {}: {e}", program.to_string_lossy()));
        }
    };
    let (send, lines) = mpsc::sync_channel::<Line>(1024);
    if let Some(out) = child.stdout.take() {
        pass_through(out, std::io::stdout(), "stdout", send.clone());
    }
    if let Some(out) = child.stderr.take() {
        pass_through(out, std::io::stderr(), "stderr", send.clone());
    }
    drop(send);

    let mut recorder = Recorder { statements: Statements::new(&source), key, keep_text: o.keep_text, messages: Vec::new(), by_key: HashMap::new(),
        events: Vec::new(), tail: VecDeque::new(), spans: Vec::new(), saved_spans: 0, lines: 0, matched: 0, metrics: 0, dropped: 0 };
    let mut saved = Instant::now();
    let mut exited: Option<(ExitStatus, Instant)> = None;
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok((stream, bytes)) => recorder.line(stream, &String::from_utf8_lossy(&bytes), began.elapsed().as_millis() as i64),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if exited.is_none() {
                    exited = child.try_wait().map_err(err)?.map(|s| (s, Instant::now()));
                }
            }
        }
        if exited.is_some_and(|(_, at)| at.elapsed() > AFTER_EXIT) {
            break;
        }
        if saved.elapsed() > Duration::from_secs(1) {
            // What failed to save stays in memory for the next attempt.
            let _ = recorder.save(&mut runs, seq);
            saved = Instant::now();
            if exited.is_none() {
                exited = child.try_wait().map_err(err)?.map(|s| (s, Instant::now()));
            }
        }
    }
    let status = match exited {
        Some((status, _)) => status,
        // Both streams can close before the program ends.
        None => loop {
            if let Some(status) = child.try_wait().map_err(err)? {
                break status;
            }
            if saved.elapsed() > Duration::from_secs(1) {
                let _ = recorder.save(&mut runs, seq);
                saved = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(10));
        },
    };
    let duration = began.elapsed().as_millis() as i64;
    let changed = read_source(&o.root, false).map_or(true, |s| s.sha256 != source.sha256);
    let mut finish = || -> Result<()> {
        recorder.save(&mut runs, seq)?;
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal: Option<i32> = None;
        runs.conn.execute("UPDATE runs_v1 SET status=?2, exit_code=?3, signal=?4, duration_ms=?5, source_changed=?6, updated_unix_ms=?7 WHERE seq=?1",
            params![seq, if status.code().is_some() { "finished" } else { "signalled" }, status.code(), signal, duration, changed, now_ms()]).map_err(err)?;
        runs.prune(o.keep_runs, o.max_bytes, seq)?;
        Ok(())
    };
    let problem = finish().err();
    let errors = recorder.messages.iter().filter(|m| m.severity >= Some(ERROR)).count();
    let summary = format!("recorded {run_id}: {} lines, {} tied to a source line, {errors} distinct errors, {} spans",
        recorder.lines, recorder.matched, recorder.spans.len());
    Ok(Outcome { run_id, status, problem, summary })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statements(text: &str) -> Statements {
        let mut source = Source { sha256: String::new(), units: BTreeMap::new(), scans: Vec::new() };
        source.units.insert("src/app.atto".into(), sha(text.as_bytes()));
        source.scans.push(("src/app.atto".into(), signals::scan(text)));
        Statements::new(&source)
    }

    #[test]
    fn a_line_goes_to_its_most_specific_statement() {
        let s = statements(r#"
fnc a(): void { stdio.println("connected to " + host); }
fnc b(): void { stdio.println("connected to primary " + host); }
fnc c(): void { stdio.println("retrying"); }
fnc d(): void { stdio.println("retrying"); }
fnc e(): void { stdio.println(x + " - " + y + "ms"); }
"#);
        let at = |line: &str| s.best(line).0.iter().map(|i| s.all[*i].function.clone()).collect::<Vec<_>>();
        assert_eq!(at("connected to primary db1"), ["b"]);
        assert_eq!(at("connected to db1"), ["a"]);
        assert_eq!(at("2026-01-01 INFO connected to db1"), ["a"]);
        assert!(at("disconnected to db1").is_empty());
        assert_eq!(at("retrying"), ["c", "d"]);
        assert!(at("disk - 12ms").is_empty());
    }

    #[test]
    fn anchors_find_what_trying_every_statement_finds() {
        let text: String = (0..200).map(|i| format!("fnc f{i}(): void {{ stdio.println(\"step {} of \" + n + \" for é{}\"); }}\n", i % 50, i)).collect();
        let s = statements(&text);
        for i in 0..200 {
            let line = format!("step {} of 9 for é{i}", i % 50);
            let slow: Vec<usize> = {
                let hits: Vec<(usize, (usize, bool))> = s.all.iter().enumerate().filter_map(|(i, t)| Some((i, match_template(&t.template, &line)?))).collect();
                let top = hits.iter().map(|(_, (c, w))| (*w, *c)).max().unwrap();
                hits.iter().filter(|(_, (c, w))| (*w, *c) == top).map(|(i, _)| *i).collect()
            };
            assert_eq!(s.best(&line).0, slow, "{line}");
        }
    }

    #[test]
    fn varying_text_has_one_shape() {
        assert_eq!(shape("took 12ms id 9f86d081884c 'ann'"), shape("took 7ms id aa11bb22cc33 'bob'"));
        assert_ne!(shape("disk full"), shape("disk slow"));
        assert_eq!(shape("can't open 5"), "can't open #");
        assert_eq!(plain("\u{1b}[31mred\u{1b}[0m"), "red");
    }

    #[test]
    fn locations_and_codes() {
        let s = statements("");
        assert_eq!(s.location("  at main (/home/x/src/app.atto:12:3)"), Some(("src/app.atto".into(), 12)));
        assert_eq!(s.location("other.atto:3"), None);
        assert_eq!(code("Error: E_PANIC:1"), Some("E_PANIC:1".into()));
        assert_eq!(code("E_user secret"), None);
        assert_eq!(stated_severity("Error: boom"), Some(17));
    }
}
