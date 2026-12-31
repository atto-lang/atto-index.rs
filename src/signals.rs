//! Operational signals: log statements, spans, metrics, error handling,
//! outbound I/O, configuration and similar sites, read from source tokens.
//!
//! `atto-index-facts-v1` deliberately carries no string literals, and a unit
//! the compiler rejects has no facts at all. This layer fills that gap from
//! the source text already stored in `units.source`. It is lexical evidence:
//! it never writes to a facts table, and answers built on it say so.
//! See `docs/OPERATIONAL_QUESTIONS_V1.md`.

use rusqlite::{params, Transaction};
use serde_json::{json, Map, Value};

use crate::store::Store;
use crate::{err, Result};

/// Bump when extraction changes; `backfill` rescans units from older versions.
pub const EXTRACTOR: i64 = 2;
const MAX_SITES: usize = 20_000;
const MAX_TEMPLATE: usize = 2_000;
/// Stands for any runtime value inside a message template.
pub const HOLE: &str = "<*>";

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Ident,
    Str,
    Num,
    Punct,
}

#[derive(Debug, Clone)]
struct Tok {
    kind: Kind,
    text: String,
    line: i64,
    col: i64,
}

impl Tok {
    fn is(&self, p: &str) -> bool {
        self.kind == Kind::Punct && self.text == p
    }
    fn word(&self, w: &str) -> bool {
        self.kind == Kind::Ident && self.text == w
    }
}

#[derive(Debug, Clone)]
pub struct Site {
    pub kind: &'static str,
    pub name: String,
    pub function: String,
    pub line: i64,
    pub col: i64,
    pub severity: Option<i64>,
    pub template: Option<String>,
    pub attrs: Value,
}

#[derive(Debug, Clone)]
pub struct Declaration {
    pub name: String,
    pub line: i64,
    pub end_line: i64,
}

#[derive(Debug, Clone)]
pub struct Call {
    pub name: String,
    pub function: String,
    pub line: i64,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub functions: Vec<Declaration>,
    pub sites: Vec<Site>,
    pub calls: Vec<Call>,
    /// Why the scan may be incomplete, if it may be.
    pub problem: Option<String>,
}

struct Lexed {
    toks: Vec<Tok>,
    comments: Vec<(i64, i64, String)>,
    problem: Option<String>,
}

/// Same string and comment rules as the reference compiler's lexer: `"` and
/// `'` strings end on their line, block comments nest, and `@|...|` /
/// `@@TAG|...TAG|` are pipe templates. Recovers instead of rejecting.
fn lex(source: &str) -> Lexed {
    let c: Vec<char> = source.chars().collect();
    let mut out = Lexed {
        toks: Vec::new(),
        comments: Vec::new(),
        problem: None,
    };
    let (mut i, mut line, mut col) = (0usize, 1i64, 1i64);
    macro_rules! bump {
        () => {{
            if c[i] == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
            i += 1;
        }};
    }
    while i < c.len() {
        let ch = c[i];
        let (l0, c0) = (line, col);
        let next = c.get(i + 1).copied();
        if ch.is_whitespace() {
            bump!();
        } else if ch == '/' && next == Some('/') {
            let from = i;
            while i < c.len() && c[i] != '\n' {
                bump!();
            }
            out.comments.push((l0, c0, c[from..i].iter().collect()));
        } else if ch == '/' && next == Some('*') {
            let (from, mut depth) = (i, 0usize);
            while i < c.len() {
                let n = c.get(i + 1).copied();
                if c[i] == '/' && n == Some('*') {
                    depth += 1;
                    bump!();
                    bump!();
                } else if c[i] == '*' && n == Some('/') {
                    depth -= 1;
                    bump!();
                    bump!();
                    if depth == 0 {
                        break;
                    }
                } else {
                    bump!();
                }
            }
            if depth != 0 {
                out.problem = Some(format!("unterminated block comment at line {l0}"));
            }
            out.comments.push((l0, c0, c[from..i].iter().collect()));
        } else if ch == '"' || ch == '\'' {
            let mut end = i + 1;
            while end < c.len() && c[end] != ch && c[end] != '\n' {
                end += if c[end] == '\\' { 2 } else { 1 };
            }
            if end >= c.len() || c[end] != ch {
                // A lone quote. Skip only the quote so later code is still read.
                out.problem = Some(format!("unterminated string at line {l0}"));
                bump!();
                continue;
            }
            let text = unescape(&c[i + 1..end]);
            while i <= end {
                bump!();
            }
            out.toks.push(Tok { kind: Kind::Str, text, line: l0, col: c0 });
        } else if ch == '@' && matches!(next, Some('|' | '@')) {
            match pipe_template(&c, i) {
                Some((end, text)) => {
                    while i < end {
                        bump!();
                    }
                    out.toks.push(Tok { kind: Kind::Str, text, line: l0, col: c0 });
                }
                None => {
                    out.problem = Some(format!("unterminated pipe template at line {l0}"));
                    bump!();
                }
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            let from = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                bump!();
            }
            out.toks.push(Tok {
                kind: if ch.is_ascii_digit() { Kind::Num } else { Kind::Ident },
                text: c[from..i].iter().collect(),
                line: l0,
                col: c0,
            });
        } else {
            let two: String = [Some(ch), next].iter().flatten().collect();
            let text = if matches!(two.as_str(), "==" | "!=" | "<=" | ">=" | "=>" | "->" | "+=" | "++") {
                two
            } else {
                ch.to_string()
            };
            for _ in 0..text.chars().count() {
                bump!();
            }
            out.toks.push(Tok { kind: Kind::Punct, text, line: l0, col: c0 });
        }
    }
    out
}

fn unescape(body: &[char]) -> String {
    let mut s = String::new();
    let mut i = 0;
    while i < body.len() {
        if body[i] != '\\' || i + 1 == body.len() {
            s.push(body[i]);
            i += 1;
            continue;
        }
        i += 1;
        match body[i] {
            'n' => s.push('\n'),
            'r' => s.push('\r'),
            't' => s.push('\t'),
            'u' if body.get(i + 1) == Some(&'{') => {
                let hex: String = body[i + 2..].iter().take_while(|c| **c != '}').collect();
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    s.push(ch);
                }
                i += 2 + hex.chars().count();
            }
            other => s.push(other),
        }
        i += 1;
    }
    s
}

/// `(index after the template, text)`; `${...}` holes become [`HOLE`].
fn pipe_template(c: &[char], start: usize) -> Option<(usize, String)> {
    let mut i = start + 2;
    let mut tag: &[char] = &[];
    if c[start + 1] == '@' {
        let len = c[i..].iter().take(65).position(|ch| *ch == '|')?;
        if len == 0 || c[i..i + len].iter().any(|ch| ch.is_whitespace()) {
            return None;
        }
        tag = &c[i..i + len];
        i += len + 1;
    }
    let mut s = String::new();
    while i < c.len() {
        if c[i..].starts_with(tag) && c.get(i + tag.len()) == Some(&'|') {
            return Some((i + tag.len() + 1, s));
        }
        if c[i] == '\\' && matches!(c.get(i + 1), Some('\\' | '|' | '$')) {
            s.push(c[i + 1]);
            i += 2;
        } else if c[i] == '$' && c.get(i + 1) == Some(&'{') {
            i += 2 + c[i + 2..].iter().position(|ch| *ch == '}')? + 1;
            s.push_str(HOLE);
        } else {
            s.push(c[i]);
            i += 1;
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    Function,
    Container,
    Loop,
    Try,
    Handler,
    Other,
}

#[derive(Debug, Clone)]
struct Region {
    block: Block,
    name: String,
    /// First header token, body start (after the opener) and body end.
    head: usize,
    from: usize,
    to: usize,
    closer: &'static str,
}

const CONTROL: &[&str] = &[
    "if", "elif", "else", "while", "for", "loop", "match", "switch", "return", "catch", "try",
    "finally", "defer", "recover", "do", "then", "new", "throw", "raise", "spawn", "await",
];

fn header(toks: &[Tok], head: usize, at: usize, outer: Option<&Region>, in_fn: bool) -> (Block, String) {
    let h = &toks[head..at];
    let has = |w: &str| h.iter().any(|t| t.word(w));
    let after = |w: &str| {
        h.iter()
            .position(|t| t.word(w))
            .and_then(|i| h.get(i + 1))
            .filter(|t| t.kind == Kind::Ident)
            .map(|t| t.text.clone())
    };
    let first = h.iter().find(|t| t.kind == Kind::Ident).map(|t| t.text.as_str());
    let qualified = |name: &str| match outer {
        Some(r) if !r.name.is_empty() => format!("{}.{name}", r.name),
        _ => name.to_string(),
    };
    for w in ["fnc", "routine", "fn"] {
        if let Some(name) = after(w) {
            return (Block::Function, qualified(&name));
        }
    }
    if h.last().is_some_and(|t| t.word("try")) {
        return (Block::Try, String::new());
    }
    if has("recover") || first == Some("catch") {
        return (Block::Handler, String::new());
    }
    if matches!(first, Some("while" | "for" | "loop")) {
        return (Block::Loop, String::new());
    }
    if !in_fn {
        for w in ["module", "actor", "isoactor", "class", "supervisor", "namespace", "trait", "struct", "impl"] {
            if let Some(name) = after(w) {
                // Modules are not part of a compiler qname.
                let name = if w == "module" || w == "namespace" { String::new() } else { name };
                return (Block::Container, name);
            }
        }
        // `pub finish(mut self)(...): T {` or `receive(...): void {`
        if outer.is_some() {
            if let Some(i) = h.iter().position(|t| t.is("(")) {
                if i > 0 && h[i - 1].kind == Kind::Ident && !CONTROL.contains(&h[i - 1].text.as_str()) {
                    return (Block::Function, qualified(&h[i - 1].text));
                }
            }
        }
    }
    (Block::Other, String::new())
}

fn regions(toks: &[Tok]) -> (Vec<Region>, bool) {
    let mut open: Vec<Region> = Vec::new();
    let mut done: Vec<Region> = Vec::new();
    let mut head = 0;
    let mut parens = 0i32;
    let mut balanced = true;
    for (i, t) in toks.iter().enumerate() {
        let closer = if t.is("{") {
            Some("}")
        } else if t.word("do") && toks[head..i].iter().any(|t| t.word("while") || t.word("for")) {
            Some("done")
        } else if t.is(":")
            && toks.get(i + 1).is_some_and(|n| n.is(":") && n.line == t.line)
            && toks.get(i + 2).is_some_and(|n| n.line > t.line)
            && toks[head..i].iter().any(|t| t.is(")"))
        {
            // `name(...) -> T ::` opens a body that `end` closes.
            Some("end")
        } else if t.word("as")
            && !toks.get(i + 1).is_some_and(|n| n.is("{"))
            && toks[head..i]
                .iter()
                .any(|t| ["module", "actor", "isoactor", "class", "supervisor"].contains(&t.text.as_str()))
            && toks[head..i].iter().any(|t| t.word("define") || t.word("module"))
        {
            Some("end")
        } else {
            None
        };
        if let Some(closer) = closer {
            let outer = open.iter().rev().find(|r| r.block == Block::Container);
            let in_fn = open.iter().any(|r| r.block == Block::Function);
            let (block, name) = header(toks, head, i, outer, in_fn);
            open.push(Region { block, name, head, from: i + 1, to: toks.len(), closer });
            head = i + 1;
        } else if t.is("}") || t.word("end") || t.word("done") {
            // `end` / `done` close only their own openers; elsewhere they may be names.
            if open.last().is_some_and(|r| r.closer == t.text) {
                let mut r = open.pop().unwrap_or_else(|| unreachable!());
                r.to = i;
                done.push(r);
                head = i + 1;
            } else if t.is("}") {
                balanced = false;
                if let Some(at) = open.iter().rposition(|r| r.closer == "}") {
                    for mut r in open.drain(at..) {
                        r.to = i;
                        done.push(r);
                    }
                }
                head = i + 1;
            }
        } else if t.is("(") {
            parens += 1;
        } else if t.is(")") {
            parens -= 1;
        } else if (t.is(";") && parens <= 0 && !toks.get(i + 1).is_some_and(|n| n.word("do"))) || t.word("then") || t.word("fi") {
            head = i + 1;
            parens = 0;
        }
    }
    balanced &= open.is_empty();
    done.extend(open);
    done.sort_by_key(|r| r.from);
    (done, balanced)
}

/// Index of the token matching the opener at `at`.
fn matching(toks: &[Tok], at: usize) -> usize {
    let mut depth = 0i32;
    for (i, t) in toks.iter().enumerate().skip(at) {
        if t.kind == Kind::Punct {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    depth -= 1;
                    if depth == 0 {
                        return i;
                    }
                }
                _ => {}
            }
        }
    }
    toks.len()
}

fn split<'a>(toks: &'a [Tok], sep: &str) -> Vec<&'a [Tok]> {
    let (mut out, mut from, mut depth) = (Vec::new(), 0, 0i32);
    for (i, t) in toks.iter().enumerate() {
        if t.kind == Kind::Punct {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                s if s == sep && depth == 0 => {
                    out.push(&toks[from..i]);
                    from = i + 1;
                }
                _ => {}
            }
        }
    }
    if from < toks.len() {
        out.push(&toks[from..]);
    }
    out
}

/// Constant text of a concatenation, with [`HOLE`] for every other operand.
fn template(expr: &[Tok]) -> String {
    let mut s = String::new();
    for part in split(expr, "+") {
        match part {
            [t] if t.kind == Kind::Str => s.push_str(&t.text),
            _ if s.ends_with(HOLE) => {}
            _ => s.push_str(HOLE),
        }
    }
    if s.len() > MAX_TEMPLATE {
        let mut n = MAX_TEMPLATE;
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        s.truncate(n);
        s.push_str(HOLE);
    }
    s
}

/// Dotted value names read by an expression (call names excluded).
fn values(expr: &[Tok]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < expr.len() {
        if expr[i].kind != Kind::Ident {
            i += 1;
            continue;
        }
        let mut name = expr[i].text.clone();
        i += 1;
        while i + 1 < expr.len() && expr[i].is(".") && expr[i + 1].kind == Kind::Ident {
            name = format!("{name}.{}", expr[i + 1].text);
            i += 2;
        }
        let call = expr.get(i).is_some_and(|t| t.is("("));
        if call {
            // `user.email.trim()` still reads `user.email`.
            match name.rsplit_once('.') {
                Some((receiver, _)) => name = receiver.to_string(),
                None => continue,
            }
        }
        if !out.contains(&name) && !matches!(name.as_str(), "true" | "false" | "self" | "new") {
            out.push(name);
        }
    }
    out
}

fn words(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut lower = false;
    for ch in name.chars() {
        if !ch.is_alphanumeric() || (ch.is_uppercase() && lower) {
            out.push(String::new());
        }
        if ch.is_alphanumeric() {
            out.last_mut().unwrap_or_else(|| unreachable!()).extend(ch.to_lowercase());
        }
        lower = ch.is_lowercase();
    }
    out.retain(|w| !w.is_empty());
    out
}

/// OWASP "data to exclude" names that are recognisable from an identifier.
fn sensitive(name: &str) -> bool {
    let w = words(name);
    let any = |list: &[&str]| w.iter().any(|x| list.contains(&x.as_str()));
    any(&[
        "password", "passwd", "passphrase", "pwd", "secret", "secrets", "credential", "credentials",
        "token", "jwt", "cookie", "ssn", "cvv", "authorization", "apikey",
    ]) || (any(&["key"]) && any(&["api", "private", "encryption", "signing", "access"]))
        || (any(&["session"]) && any(&["id"]))
        || (any(&["card"]) && any(&["number"]))
}

/// Names that usually have unbounded values, which multiply metric series.
fn high_cardinality(name: &str) -> bool {
    let w = words(name);
    w.last().is_some_and(|x| matches!(x.as_str(), "id" | "uuid" | "email" | "url" | "ip" | "timestamp"))
        || w.iter().any(|x| x == "path" || x == "query")
}

/// OpenTelemetry SeverityNumber (first value of each range).
pub(crate) fn severity(level: &str) -> Option<i64> {
    match level.to_ascii_lowercase().as_str() {
        "trace" => Some(1),
        "debug" => Some(5),
        "info" | "notice" => Some(9),
        "warn" | "warning" => Some(13),
        "error" | "err" => Some(17),
        "fatal" | "critical" | "panic" => Some(21),
        _ => None,
    }
}

pub(crate) fn prefix_severity(template: &str) -> Option<i64> {
    let t = template.trim_start_matches(['[', '(', ' ']);
    let word: String = t.chars().take_while(|c| c.is_alphabetic()).collect();
    let rest = t[word.len()..].chars().next();
    // Only an upper-case level or `error:`; "error rate is" is prose.
    if word.len() < 4 || !(word.chars().all(char::is_uppercase) || rest == Some(':')) {
        return None;
    }
    severity(&word)
}

const RESOURCES: &[(&str, &str)] = &[
    ("http", "http"), ("https", "http"), ("grpc", "rpc"), ("rpc", "rpc"),
    ("net", "network"), ("tcp", "network"), ("udp", "network"), ("socket", "network"), ("dns", "network"),
    ("db", "database"), ("sql", "database"), ("redis", "database"), ("postgres", "database"),
    ("nats", "queue"), ("kafka", "queue"), ("s3", "storage"), ("fs", "filesystem"), ("file", "filesystem"),
];
const IO_VERBS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "request", "fetch", "send", "recv", "receive",
    "connect", "accept", "bind", "open", "read", "write", "query", "execute", "exec", "publish",
    "subscribe", "remove", "create", "exists", "metadata", "copy", "rename", "set", "resolve",
    "lookup", "is",
];
const PREDICATES: &[&str] = &["valid", "admissible", "status", "success", "may"];

struct Extractor<'a> {
    toks: &'a [Tok],
    regions: Vec<Region>,
    sites: Vec<Site>,
    calls: Vec<Call>,
}

impl Extractor<'_> {
    fn enclosing(&self, at: usize, block: Block) -> Option<&Region> {
        self.regions.iter().rev().find(|r| r.block == block && r.from <= at && at < r.to)
    }

    fn function(&self, at: usize) -> String {
        // The outermost function: closures belong to their declaration.
        self.regions
            .iter()
            .find(|r| r.block == Block::Function && r.from <= at && at < r.to)
            .map(|r| r.name.clone())
            .unwrap_or_default()
    }

    fn push(&mut self, kind: &'static str, at: usize, name: &str, severity: Option<i64>, template: Option<String>, attrs: Value) {
        let t = &self.toks[at];
        self.sites.push(Site {
            kind,
            name: name.to_string(),
            function: self.function(at),
            line: t.line,
            col: t.col,
            severity,
            template: template.as_deref().map(redact),
            attrs,
        });
    }

    /// `val x = <here>` -> `x`
    fn assigned(&self, at: usize) -> Option<&str> {
        if at < 2 || !self.toks[at - 1].is("=") {
            return None;
        }
        Some(&self.toks[at - 2]).filter(|t| t.kind == Kind::Ident).map(|t| t.text.as_str())
    }

    /// `name.finish()`, `name.close()` or `x.close(name)` in the same function.
    fn released(&self, at: usize, name: &str) -> bool {
        let ends = |t: &Tok| matches!(t.text.as_str(), "finish" | "end" | "close" | "shutdown");
        let (from, to) = self.regions.iter()
            .find(|r| r.block == Block::Function && r.from <= at && at < r.to)
            .map_or((0, self.toks.len()), |r| (r.from, r.to));
        self.toks[from..to].windows(3).any(|t| {
            (t[0].word(name) && t[1].is(".") && ends(&t[2])) || (ends(&t[0]) && t[1].is("(") && t[2].word(name))
        })
    }

    fn log(&mut self, at: usize, name: &str, channel: &str, level: Option<i64>, message: &[Tok], all: &[Tok]) {
        let text = template(message);
        let level = level.or_else(|| prefix_severity(&text));
        // Strings the message is built from are text; everything else is data.
        let data = values(all);
        let hot: Vec<&String> = data.iter().filter(|v| sensitive(v)).collect();
        let constant = text.replace(HOLE, "").chars().filter(|c| c.is_alphabetic()).count();
        let attrs = json!({"channel": channel, "values": data, "sensitive": hot,
            "in_loop": self.enclosing(at, Block::Loop).is_some(), "searchable": constant >= 4});
        self.push("log", at, name, level, Some(text), attrs);
    }

    fn call(&mut self, at: usize, name: &str, open: usize) {
        let toks = self.toks;
        let close = matching(toks, open);
        let inner = &toks[(open + 1).min(close)..close];
        let args = split(inner, ",");
        let literal = |i: usize| match args.get(i) {
            Some([t]) if t.kind == Kind::Str => Some(t.text.clone()),
            _ => None,
        };
        let path: Vec<&str> = name.split('.').collect();
        let (root, last) = (path[0], path[path.len() - 1]);
        let w = words(last);
        let verb = w.first().map(String::as_str).unwrap_or("");
        let none: &[Tok] = &[];

        // Logs. `stdio` is program output as well as logging, so keep the channel.
        let writes = matches!(last, "println" | "print" | "eprintln" | "eprint" | "write" | "write_line" | "log");
        if writes && (root == "stdio" || name.starts_with("process.std")) {
            return self.log(at, name, "stdio", None, args.first().copied().unwrap_or(none), inner);
        }
        if name == "otel.log" && args.len() == 5 {
            let level = literal(3).and_then(|l| severity(&l));
            return self.log(at, name, "logger", level, args[4], inner);
        }
        if matches!(root, "log" | "logger") && path.len() == 2 {
            if let Some(level) = severity(last) {
                return self.log(at, name, "logger", Some(level), args.first().copied().unwrap_or(none), inner);
            }
        }
        if last == "event" && args.len() == 2 {
            if let Some(level) = literal(0).and_then(|l| severity(&l)) {
                return self.log(at, name, "span", Some(level), args[1], inner);
            }
        }

        // Spans. A span bound to a name must be finished in the same function.
        let span_name = match (root, last) {
            ("otel", "start") => Some(3),
            ("otel", "start_at") => Some(4),
            ("tracer" | "trace", "start" | "start_span" | "span") => Some(0),
            _ => None,
        };
        if let Some(i) = span_name {
            let bound = self.assigned(at).map(str::to_string);
            let finished = bound.as_ref().map(|b| self.released(at, b));
            let text = args.get(i).map(|a| template(a));
            return self.push("span", at, name, None, text, json!({"binding": bound, "finished": finished}));
        }

        // Metrics.
        let metric = match (root, last) {
            ("otel", "metric") => Some((2, literal(3))),
            ("metrics" | "metric" | "meter", "counter" | "gauge" | "histogram") => Some((0, Some(last.to_string()))),
            _ => None,
        };
        if let Some((i, instrument)) = metric {
            let labels: Vec<String> = values(inner).into_iter().filter(|v| high_cardinality(v)).collect();
            let text = args.get(i).map(|a| template(a));
            return self.push("metric", at, name, None, text,
                json!({"instrument": instrument, "high_cardinality": labels}));
        }

        // Failure.
        if matches!(name, "panic" | "unreachable" | "todo" | "assert") || (path.len() > 1 && matches!(last, "unwrap" | "expect")) {
            let text = args.iter().find(|a| a.iter().any(|t| t.kind == Kind::Str)).map(|a| template(a));
            return self.push("crash", at, last, Some(21), text, json!({"values": values(inner)}));
        }
        if name == "Err" {
            return self.push("error_value", at, name, None, Some(template(inner)), json!({"values": values(inner)}));
        }

        // Waiting.
        if w.iter().any(|x| x == "timeout" || x == "deadline") {
            self.push("timeout", at, name, None, None, json!({}));
        } else if w.iter().any(|x| x == "retry" || x == "retries" || x == "backoff") {
            self.push("retry", at, name, None, None, json!({"loop": false}));
        } else if verb == "sleep" || last == "sleeper" {
            let in_loop = self.enclosing(at, Block::Loop).is_some();
            self.push("sleep", at, name, None, None, json!({"in_loop": in_loop}));
        }

        // Configuration.
        if matches!(name, "env.get" | "env.var" | "getenv" | "process.env" | "process.getenv" | "config.get") {
            let chained = toks.get(close + 1).is_some_and(|t| t.is("."))
                && toks.get(close + 2).is_some_and(|t| t.text.starts_with("unwrap_or"));
            let key = args.first().map(|a| template(a)).unwrap_or_default();
            return self.push("config", at, name, None, Some(key), json!({"has_default": args.len() > 1 || chained}));
        }

        // Exposed surface.
        let routed = literal(0).filter(|p| p.starts_with('/'));
        if let (Some(route), true) = (routed, matches!(last, "get" | "post" | "put" | "patch" | "delete" | "route" | "ws")) {
            if !matches!(root, "http" | "https" | "fs" | "file") {
                return self.push("route", at, name, None, Some(route), json!({"method": last}));
            }
        }
        if matches!(verb, "listen" | "bind") && path.len() > 1 {
            return self.push("listen", at, name, None, Some(template(inner)), json!({}));
        }

        if matches!(last, "lock" | "lock_async" | "acquire") && path.len() > 1 {
            return self.push("lock", at, name, None, None, json!({}));
        }

        // Outbound and filesystem I/O.
        let resource = RESOURCES.iter().find(|(r, _)| *r == root).map(|(_, kind)| *kind);
        if let (Some(resource), true) = (resource, path.len() == 2) {
            if w.iter().any(|x| IO_VERBS.contains(&x.as_str())) && !w.iter().any(|x| PREDICATES.contains(&x.as_str())) {
                let target = args.first().map(|a| service(template(a)));
                let acquires = matches!(verb, "open" | "connect" | "accept");
                let released = self.assigned(at).is_some_and(|b| self.released(at, b));
                self.push("io", at, name, None, target, json!({"resource": resource, "acquires": acquires, "released": released,
                    "binding": self.assigned(at)}));
            }
        }
    }

    fn walk(&mut self) {
        let toks = self.toks;
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            if t.kind == Kind::Str {
                self.string(i);
                i += 1;
                continue;
            }
            if t.kind != Kind::Ident {
                i += 1;
                continue;
            }
            let bang = toks.get(i + 1).is_some_and(|n| n.is("!")) as usize;
            match t.text.as_str() {
                "throw" | "raise" => {
                    let from = i + 1 + bang;
                    let to = (from..toks.len()).find(|k| toks[*k].is(";") || toks[*k].is("}")).unwrap_or(toks.len());
                    let expr = &toks[from.min(to)..to];
                    let ty = expr.iter().find(|t| t.kind == Kind::Ident && t.text != "new").map(|t| t.text.clone()).unwrap_or_default();
                    let paren = expr.iter().position(|t| t.is("("));
                    let text = paren.map(|p| template(&expr[p + 1..matching(expr, p).min(expr.len())]));
                    let rethrow = paren.is_none() && self.enclosing(i, Block::Handler).is_some();
                    self.push("raise", i, &ty, None, text, json!({"form": t.text, "rethrow": rethrow}));
                    i += 1;
                    continue;
                }
                "spawn" if toks.get(i + 1).is_some_and(|n| n.kind == Kind::Ident) => {
                    let name = toks[i + 1].text.clone();
                    self.push("spawn", i, &name, None, None, json!({}));
                }
                "defer" => self.push("cleanup", i, "defer", None, None, json!({})),
                _ => {}
            }
            // A dotted path followed by `(`, not preceded by `.` or a declaration keyword.
            let mut end = i;
            while end + 2 < toks.len() && toks[end + 1].is(".") && toks[end + 2].kind == Kind::Ident {
                end += 2;
            }
            let open = end + 1 + toks.get(end + 1).is_some_and(|n| n.is("!")) as usize;
            let declared = i > 0 && ["fnc", "routine", "fn"].iter().any(|w| toks[i - 1].word(w));
            if toks.get(open).is_some_and(|n| n.is("(")) && !declared {
                let mut name: String = toks[i..=end].iter().map(|t| t.text.as_str()).collect();
                if i > 0 && toks[i - 1].is(".") {
                    name.insert(0, '.'); // method on a call result
                }
                // At container level `name(` is a method declaration.
                let in_fn = self.enclosing(i, Block::Function).is_some();
                if in_fn || self.enclosing(i, Block::Container).is_none() {
                    if !CONTROL.contains(&name.as_str()) {
                        self.calls.push(Call { name: name.clone(), function: self.function(i), line: t.line });
                    }
                    self.call(i, &name, open);
                }
            }
            i = end + 1;
        }
        self.handlers();
        self.loops();
    }

    fn string(&mut self, at: usize) {
        let text = redact(&self.toks[at].text);
        let scheme = text.split_once("://").filter(|(s, rest)| {
            !s.is_empty() && s.len() < 12 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '+') && !rest.is_empty()
        });
        let host = text.split(['/', ':']).next().unwrap_or("");
        if let Some((s, rest)) = scheme {
            // Never echo credentials from `scheme://user:pass@host`.
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            let host = authority.rsplit('@').next().unwrap_or("");
            self.push("endpoint", at, s, None, Some(format!("{s}://{host}")),
                json!({"userinfo": authority.contains('@')}));
        } else if host.matches('.').count() == 3 && host.parse::<std::net::Ipv4Addr>().is_ok() {
            self.push("endpoint", at, "ip", None, Some(text.chars().take(64).collect()), json!({"userinfo": false}));
        }
        if let Some(name) = self.assigned(at).map(str::to_string) {
            let text = &self.toks[at].text;
            let placeholder = text.len() < 8 || text.contains(' ') || text.contains("${") || text.contains('<');
            if sensitive(&name) && !placeholder {
                // Location only. The value must not travel through answers.
                self.push("secret_literal", at, &name, None, None, json!({"length": self.toks[at].text.chars().count()}));
            }
        }
    }

    fn handlers(&mut self) {
        let all = self.regions.clone();
        for h in all.iter().filter(|r| r.block == Block::Handler) {
            let inside = |s: &Site| {
                let (a, b) = (&self.toks[h.from.min(self.toks.len() - 1)], self.toks.get(h.to));
                (s.line, s.col) >= (a.line, a.col) && b.is_none_or(|b| (s.line, s.col) < (b.line, b.col))
            };
            let logs = self.sites.iter().any(|s| s.kind == "log" && inside(s));
            let raises = self.sites.iter().any(|s| matches!(s.kind, "raise" | "crash") && inside(s));
            let empty = h.from >= h.to;
            // Everything in the body belongs to log calls: nothing else is done.
            let statements = split(&self.toks[h.from.min(h.to)..h.to], ";");
            let log_only = logs && statements.iter().all(|s| {
                s.first().is_some_and(|t| self.sites.iter().any(|x| x.kind == "log" && x.line == t.line && x.col == t.col))
                    || matches!(s, [t] if t.word("return"))
            });
            // Walk back over sibling handlers to the `try` this one closes.
            let mut head = h.head;
            let guarded = loop {
                match all.iter().find(|r| r.to + 1 == head) {
                    Some(r) if r.block == Block::Try => break Some(r),
                    Some(r) if r.block == Block::Handler => head = r.head,
                    _ => break None,
                }
            };
            let line = |i: usize| self.toks.get(i).map(|t| t.line);
            let disposition = if empty { "empty" } else if raises { "raises" } else if log_only { "log_only" }
                else if logs { "logs_and_handles" } else { "handles_silently" };
            let attrs = json!({"disposition": disposition, "end_line": line(h.to),
                "try_from": guarded.and_then(|r| line(r.from)), "try_to": guarded.and_then(|r| line(r.to))});
            let at = (h.head..h.from).find(|i| self.toks[*i].word("catch") || self.toks[*i].word("recover")).unwrap_or(h.head);
            let name = self.toks[at].text.clone();
            self.push("handler", at, &name, None, None, attrs);
        }
    }

    fn loops(&mut self) {
        for l in self.regions.clone().iter().filter(|r| r.block == Block::Loop) {
            let head = &self.toks[l.head..l.from - 1];
            let forever = head.iter().any(|t| t.word("loop")) || matches!(head, [w, .., c] if w.word("while") && (c.word("true") || c.is(")") && head.iter().any(|t| t.word("true")) && head.len() == 4))
                || matches!(head, [w, c, s] if w.word("while") && c.word("true") && s.is(";"));
            let body = &self.toks[l.from.min(l.to)..l.to];
            let retry = head.iter().chain(body).any(|t| {
                t.kind == Kind::Ident && words(&t.text).iter().any(|w| matches!(w.as_str(), "attempt" | "attempts" | "retry" | "retries"))
            });
            if retry {
                let waits = body.iter().any(|t| t.kind == Kind::Ident && words(&t.text).iter().any(|w| w == "sleep" || w == "sleeper" || w == "backoff"));
                self.push("retry", l.head, "loop", None, None, json!({"loop": true, "waits": waits, "bounded": !forever}));
            }
            if forever {
                let exits = body.iter().any(|t| ["break", "return", "throw", "raise"].iter().any(|w| t.word(w)));
                let yields = body.iter().any(|t| {
                    t.kind == Kind::Ident && (t.text.ends_with("_async") || ["await", "sleep", "sleeper", "receive", "recv", "accept", "select"].contains(&t.text.as_str()))
                });
                self.push("forever_loop", l.head, "loop", None, None, json!({"exits": exits, "yields": yields}));
            }
        }
    }
}

/// Consecutive `//` lines form one comment. A marker such as TODO starts its own.
fn paragraphs(comments: &[(i64, i64, String)]) -> Vec<(i64, i64, String)> {
    let mut out: Vec<(i64, i64, String)> = Vec::new();
    let mut last = (0, 0);
    for (line, col, text) in comments {
        let body = text.trim_matches(|c: char| matches!(c, '/' | '*' | '!') || c.is_whitespace());
        let marker = ["TODO", "FIXME", "HACK", "XXX"].iter().any(|m| body.starts_with(m));
        match out.last_mut() {
            Some(p) if last == (line - 1, *col) && text.starts_with("//") && !marker && !body.is_empty() => {
                p.2.push(' ');
                p.2.push_str(body);
            }
            _ => out.push((*line, *col, body.to_string())),
        }
        // A blank `//` line ends the paragraph.
        last = if body.is_empty() { (0, 0) } else { (*line, *col) };
    }
    out
}

/// The part of a call that can name a function in this workspace.
fn local_name(call: &str) -> Option<&str> {
    let (root, last) = (call.split('.').next()?, call.rsplit('.').next()?);
    let library = RESOURCES.iter().any(|(r, _)| *r == root)
        || matches!(root, "stdio" | "otel" | "process" | "env" | "metrics" | "time" | "timer");
    (!library || root == call).then_some(last)
}

/// Replace credentials written into source text with [`HOLE`], so stored
/// templates never carry them and still match what the program prints:
/// `scheme://user:pass@host` and `password=...` style pairs.
fn redact(text: &str) -> String {
    let mut urls = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        urls.push_str(before);
        let word = &after[..after.find(char::is_whitespace).unwrap_or(after.len())];
        let authority = word.split(['/', '?', '#']).next().unwrap_or("");
        let port = authority.rsplit_once(':').map_or("", |(_, p)| p);
        // `user:pa/ss@host` is not a valid URL, but people write it.
        let odd = !authority.starts_with('[') && !port.is_empty() && !port.contains(HOLE) && !port.bytes().all(|b| b.is_ascii_digit());
        let secret = if let Some(end) = authority.rfind('@') {
            0..end
        } else if odd {
            match word.rfind('@') {
                Some(end) => 0..end,
                None => authority.len() - port.len()..authority.len(),
            }
        } else {
            0..0
        };
        urls.push_str(&after[..secret.start]);
        if !secret.is_empty() {
            urls.push_str(HOLE);
        }
        rest = &after[secret.end..];
    }
    urls.push_str(rest);

    let mut out = String::new();
    let mut rest = urls.as_str();
    while let Some(at) = rest.find('=') {
        let (before, after) = rest.split_at(at + 1);
        out.push_str(before);
        rest = after;
        let head = &before[..at];
        let name = head.rsplit(|c: char| !(c.is_alphanumeric() || "_-.".contains(c))).next().unwrap_or("");
        let in_query = head[..head.len() - name.len()].ends_with(['?', '&']);
        let named = sensitive(name) || (in_query && ["key", "sig", "signature"].iter().any(|k| name.eq_ignore_ascii_case(k)));
        let value = rest.find(|c: char| c.is_whitespace() || "&;,\"')=".contains(c)).unwrap_or(rest.len());
        if named && value > 0 {
            out.push_str(HOLE);
            rest = &rest[value..];
        }
    }
    out.push_str(rest);
    out
}

/// Only what locates a service: no user, password, query or fragment.
fn service(target: String) -> String {
    let target = redact(&target);
    let Some((scheme, rest)) = target.split_once("://") else { return target };
    let place = rest.split(['?', '#']).next().unwrap_or("");
    let (authority, path) = place.split_at(place.find('/').unwrap_or(place.len()));
    format!("{scheme}://{}{path}", authority.rsplit('@').next().unwrap_or(""))
}

/// Scan one file. A fault in the scanner costs that file, reported as a
/// problem, and never the update or the command that asked for it.
pub fn scan(source: &str) -> Scan {
    std::panic::catch_unwind(|| scan_source(source))
        .unwrap_or_else(|_| Scan { problem: Some("the scanner failed on this file".into()), ..Scan::default() })
}

fn scan_source(source: &str) -> Scan {
    let lexed = lex(source);
    if lexed.toks.is_empty() {
        return Scan { problem: lexed.problem, ..Scan::default() };
    }
    let (regions, balanced) = regions(&lexed.toks);
    let mut x = Extractor { toks: &lexed.toks, regions, sites: Vec::new(), calls: Vec::new() };
    x.walk();
    for (line, col, body) in &paragraphs(&lexed.comments) {
        let short: String = redact(body).chars().take(400).collect();
        let has = |list: &[&str]| body.split(|c: char| !c.is_alphanumeric()).any(|w| list.contains(&w));
        let lower = body.to_lowercase();
        let reasons = ["because", "must", "never", "why", "invariant", "otherwise", "instead", "important"];
        let kind = if has(&["TODO", "FIXME", "HACK", "XXX"]) {
            "marker"
        } else if lower.split(|c: char| !c.is_alphanumeric()).any(|w| reasons.contains(&w)) {
            "rationale"
        } else {
            continue;
        };
        // Attribute the comment to the declaration it sits in, else unattributed.
        let function = x.regions.iter()
            .find(|r| r.block == Block::Function && lexed.toks[r.head].line <= *line
                && lexed.toks.get(r.to).is_none_or(|t| *line <= t.line))
            .map(|r| r.name.clone()).unwrap_or_default();
        x.sites.push(Site { kind, name: "comment".into(), function, line: *line, col: *col,
            severity: None, template: Some(short), attrs: json!({}) });
    }
    x.sites.sort_by(|a, b| (a.line, a.col, a.kind).cmp(&(b.line, b.col, b.kind)));
    let mut problem = lexed.problem;
    if !balanced {
        problem.get_or_insert_with(|| "unbalanced blocks; enclosing functions may be wrong".into());
    }
    if x.sites.len() > MAX_SITES {
        x.sites.truncate(MAX_SITES);
        problem = Some(format!("more than {MAX_SITES} sites; the rest were dropped"));
    }
    let last = lexed.toks.last().map_or(1, |t| t.line);
    let functions = x.regions.iter().filter(|r| r.block == Block::Function).map(|r| Declaration {
        name: r.name.clone(),
        line: lexed.toks[r.head].line,
        end_line: lexed.toks.get(r.to).map_or(last, |t| t.line),
    }).collect();
    Scan { functions, sites: x.sites, calls: x.calls, problem }
}

pub fn is_test_path(path: &str) -> bool {
    path.split('/').any(|p| matches!(p, "tests" | "test" | "fixtures" | "examples" | "benchmarks"))
        || path.ends_with("_test.atto") || path.ends_with(".test.atto")
}

/// Replace one unit's signals. Runs inside the transaction that replaced its facts.
pub(crate) fn index_unit(tx: &Transaction<'_>, unit_id: i64, path: &str, source: Option<&str>) -> Result<()> {
    for table in ["op_scans_v1", "op_functions_v1", "op_sites_v1", "op_calls_v1"] {
        tx.execute(&format!("DELETE FROM {table} WHERE unit_id=?1"), [unit_id]).map_err(err)?;
    }
    // No stored source: leave the unit unscanned, which answers report.
    let Some(source) = source else { return Ok(()) };
    let scan = scan(source);
    let known: Vec<(String, String, i64)> = {
        let mut st = tx.prepare_cached("SELECT key,qname,line FROM functions WHERE unit_id=?1").map_err(err)?;
        let rows = st.query_map([unit_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    let key = |name: &str, line: i64| {
        known.iter().filter(|(_, q, l)| q == name && *l <= line).max_by_key(|(_, _, l)| *l).map(|(k, _, _)| k.as_str())
    };
    tx.execute("INSERT INTO op_scans_v1(unit_id,extractor,is_test,problem) VALUES(?1,?2,?3,?4)",
        params![unit_id, EXTRACTOR, is_test_path(path), scan.problem]).map_err(err)?;
    let mut f = tx.prepare_cached("INSERT INTO op_functions_v1(unit_id,name,last,fn,line,end_line) VALUES(?1,?2,?3,?4,?5,?6)").map_err(err)?;
    for d in &scan.functions {
        f.execute(params![unit_id, d.name, d.name.rsplit('.').next(), key(&d.name, d.end_line), d.line, d.end_line]).map_err(err)?;
    }
    let mut s = tx.prepare_cached("INSERT INTO op_sites_v1(unit_id,kind,name,fn_name,fn,line,col,severity,template,attrs) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)").map_err(err)?;
    for x in &scan.sites {
        s.execute(params![unit_id, x.kind, x.name, x.function, key(&x.function, x.line), x.line, x.col,
            x.severity, x.template, x.attrs.to_string()]).map_err(err)?;
    }
    let mut c = tx.prepare_cached("INSERT INTO op_calls_v1(unit_id,fn_name,name,last,line) VALUES(?1,?2,?3,?4,?5)").map_err(err)?;
    for x in &scan.calls {
        c.execute(params![unit_id, x.function, x.name, local_name(&x.name), x.line]).map_err(err)?;
    }
    Ok(())
}

/// Scan units indexed before this layer (or by an older extractor). Derived
/// rows only: the generation does not move, and nothing is written when
/// every unit is current.
pub fn backfill(store: &mut Store) -> Result<usize> {
    const STALE: &str = "FROM units u LEFT JOIN op_scans_v1 s ON s.unit_id=u.id AND s.extractor=?1 WHERE s.unit_id IS NULL AND u.source IS NOT NULL";
    let pending: bool = store.conn
        .query_row(&format!("SELECT EXISTS(SELECT 1 {STALE})"), [EXTRACTOR], |r| r.get(0)).map_err(err)?;
    if !pending {
        return Ok(0);
    }
    let tx = store.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let ids: Vec<i64> = {
        let mut st = tx.prepare(&format!("SELECT u.id {STALE}")).map_err(err)?;
        let rows = st.query_map([EXTRACTOR], |r| r.get(0)).map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    for id in &ids {
        let (path, source): (String, String) = tx
            .query_row("SELECT path,source FROM units WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
        index_unit(&tx, *id, &path, Some(&source))?;
    }
    tx.commit().map_err(err)?;
    Ok(ids.len())
}

/// How well `message` fits `template`: matched constant characters and
/// whether the whole message is explained. None when it does not fit.
pub fn match_template(template: &str, message: &str) -> Option<(usize, bool)> {
    let template = template.trim_end_matches(['\n', '\r']);
    let message = message.trim_end_matches(['\n', '\r']);
    let parts: Vec<&str> = template.split(HOLE).collect();
    let constant: usize = parts.iter().map(|p| p.trim().chars().count()).sum();
    if constant < 3 {
        return None;
    }
    let (mut at, mut start) = (0, None);
    for p in parts.iter().filter(|p| !p.is_empty()) {
        let found = message[at..].find(p)? + at;
        start.get_or_insert(found);
        at = found + p.len();
    }
    let head = template.starts_with(HOLE) || start == Some(0);
    let tail = template.ends_with(HOLE) || message.ends_with(parts.last().copied().unwrap_or(""));
    Some((constant, head && tail && (at == message.len() || parts.len() > 1)))
}

pub(crate) fn attrs_object(raw: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(raw).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of<'a>(s: &'a Scan, kind: &str) -> Vec<&'a Site> {
        s.sites.iter().filter(|x| x.kind == kind).collect()
    }

    #[test]
    fn log_templates_levels_and_sensitive_values() {
        let s = scan(r#"
fnc work(int id, String api_token): int {
  // stdio.println("commented out");
  otel.log("svc", trace, "", "ERROR", "bad id " + id + " token=" + api_token);
  stdio.println("WARN: slow \"disk\"");
  stdio.println(id);
  return id;
}"#);
        let logs = of(&s, "log");
        assert_eq!(logs.len(), 3);
        assert_eq!(logs[0].template.as_deref(), Some("bad id <*> token=<*>"));
        assert_eq!(logs[0].severity, Some(17));
        assert_eq!(logs[0].function, "work");
        assert_eq!(logs[0].attrs["sensitive"], json!(["api_token"]));
        assert_eq!(logs[1].template.as_deref(), Some("WARN: slow \"disk\""));
        assert_eq!(logs[1].severity, Some(13));
        assert_eq!(logs[2].attrs["searchable"], false);
        assert_eq!(logs[2].severity, None);
        assert!(s.problem.is_none());
    }

    #[test]
    fn handler_dispositions_and_their_try_range() {
        let s = scan(r#"
fnc main(): int {
  try { risky(); } catch (e) { }
  try {
    risky();
  } catch (A a) { stdio.println("failed"); }
    catch (B b) { throw b; }
  try { risky(); } catch (e) { return 1; }
  return 0;
}"#);
        let got: Vec<&str> = of(&s, "handler").iter().map(|h| h.attrs["disposition"].as_str().unwrap()).collect();
        assert_eq!(got, ["empty", "log_only", "raises", "handles_silently"]);
        // The second catch still points at the same try block.
        assert_eq!(of(&s, "handler")[2].attrs["try_from"], 5);
        assert_eq!(of(&s, "raise")[0].attrs["rethrow"], true);
    }

    #[test]
    fn containers_methods_and_shell_style_blocks() {
        let s = scan(r#"
define module app as
  pub define class Job as
    pub run(mut self)(int n): int {
      while n > 0; do stdio.println("tick tock"); done
      stdio.println("finished");
      return n;
    }
  end
  pub fnc free(): int { stdio.println("free text"); return 0; }
end
define actor Counter as
  receive(ActorMail<int> mail): void { stdio.println("got mail"); return; }
end"#);
        let names: Vec<&str> = s.functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Job.run", "free", "Counter.receive"]);
        let logs = of(&s, "log");
        assert_eq!(logs[0].attrs["in_loop"], true);
        assert_eq!(logs[1].attrs["in_loop"], false);
        assert_eq!(logs[3].function, "Counter.receive");
        assert!(s.problem.is_none(), "{:?}", s.problem);
    }

    #[test]
    fn spans_config_io_endpoints_and_secrets() {
        let s = scan(r#"
fnc main(): int {
  val a = otel.start("svc", t, "", "request");
  val b = otel.start("svc", t, "", "orphan");
  val url = env.get("API_URL");
  val port = env.get("PORT").unwrap_or("80");
  val body = http.get("https://user:hunter22@api.example.com/v1");
  val String api_key = "sk_live_abcdef";
  val password = "";
  if http.status_valid(200) { a.finish("ok", 200); }
  return 0;
}"#);
        let spans = of(&s, "span");
        assert_eq!(spans[0].attrs["finished"], true);
        assert_eq!(spans[1].attrs["finished"], false);
        let cfg = of(&s, "config");
        assert_eq!((cfg[0].attrs["has_default"].as_bool(), cfg[1].attrs["has_default"].as_bool()), (Some(false), Some(true)));
        assert_eq!(of(&s, "io").len(), 1);
        assert_eq!(of(&s, "endpoint")[0].template.as_deref(), Some("https://api.example.com"));
        let secrets = of(&s, "secret_literal");
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].name, "api_key");
        assert!(secrets[0].template.is_none() && !secrets[0].attrs.to_string().contains("sk_live"));
    }

    #[test]
    fn loops_retries_and_recovery_from_bad_source() {
        let s = scan("fnc f(): void { while true { poll(); } while true { sleep(1); } while attempts < 3 { go(); } }");
        let forever = of(&s, "forever_loop");
        assert_eq!(forever.len(), 2);
        assert_eq!((&forever[0].attrs["yields"], &forever[1].attrs["yields"]), (&json!(false), &json!(true)));
        assert_eq!(of(&s, "retry")[0].attrs, json!({"loop":true,"waits":false,"bounded":true}));
        // Actors with braces, `::` bodies, and a comment split over lines.
        let s = scan("define isoactor A as\n  receive(M m): void { go(); }\nend\ndefine actor B as { pub fnc run(): int { return go(); } }\ndefine supervisor C as\n  async boot(X x) -> Y ::\n    // Must run first\n    // so that nothing races.\n    b.start();\n  end\nend");
        assert_eq!(s.functions.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["A.receive", "B.run", "C.boot"]);
        assert_eq!(s.calls.iter().map(|c| (c.name.as_str(), c.function.as_str())).collect::<Vec<_>>(),
            [("go", "A.receive"), ("go", "B.run"), ("b.start", "C.boot")]);
        assert_eq!(of(&s, "rationale")[0].template.as_deref(), Some("Must run first so that nothing races."));
        assert!(s.problem.is_none(), "{:?}", s.problem);
        let s = scan("fnc f(): void { val x = \"open;\n stdio.println(\"still seen\"); }");
        assert_eq!(of(&s, "log").len(), 1);
        assert!(s.problem.is_some());
        for bad in ["", "\"", "}", "{", "((", "@|", "@@", "/*", "throw", "catch {", "a.", "otel.log(", "\u{0}\\"] {
            let _ = scan(bad);
        }
    }

    #[test]
    fn symbols_outside_strings_are_one_character() {
        let s = scan("pub ∂ fnc main(): int { stdio.println(\"up\"); return 0; }\nfnc next(): int { return 1; }");
        assert_eq!(s.functions.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["main", "next"]);
        assert_eq!((of(&s, "log")[0].function.as_str(), of(&s, "log")[0].col), ("main", 25));
        // Every cut of a file with symbols of each width, ending in one.
        let text = "pub ∂ fnc f(é x): int { val a = \"∂\" + x; /* 🦀 */ throw Error(\"€\" + a); } 🦀 ∂";
        for (at, _) in text.char_indices() {
            for end in ["", "∂", "€\"", "🦀{", "=∂"] {
                assert_ne!(scan(&format!("{}{end}", &text[..at])).problem.as_deref(), Some("the scanner failed on this file"));
            }
        }
    }

    #[test]
    fn credentials_in_source_text_are_never_kept() {
        for (written, kept) in [
            ("https://user:hunter2pw@db.example/x", "https://<*>@db.example/x"),
            ("https://user:hunter2/pw@db.example/x", "https://<*>@db.example/x"),
            ("up at https://hunter2@a.example, not http://b.example:80/@me", "up at https://<*>@a.example, not http://b.example:80/@me"),
            ("host=db password=hunter2 user=me", "host=db password=<*> user=me"),
            ("https://a.example/?key=hunter2&page=2", "https://a.example/?key=<*>&page=2"),
            ("http://[::1]:80/x", "http://[::1]:80/x"),
            ("token == other", "token == other"),
            ("https://<*>:<*>/x", "https://<*>:<*>/x"),
        ] {
            assert_eq!(redact(written), kept);
        }
        let s = scan(r#"
// TODO: must rotate https://user:hunter2@c.example
fnc main(): int {
  http.get("https://user:hunter2pw@db.example/x?api_key=hunter2");
  http.get("https://db.example?api_key=hunter2");
  db.connect("host=db password=hunter2");
  stdio.println("using https://user:hunter2@db.example");
  throw Error("bad url postgres://user:hunter2@db.example/" + name);
}"#);
        assert!(!format!("{:?}", s.sites).contains("hunter2"), "{:?}", s.sites);
        let io: Vec<_> = of(&s, "io").iter().map(|x| x.template.clone().unwrap()).collect();
        assert_eq!(io, ["https://db.example/x", "https://db.example", "host=db password=<*>"]);
        let endpoints = of(&s, "endpoint");
        assert_eq!(endpoints[1].template.as_deref(), Some("https://db.example"));
        assert_eq!((&endpoints[0].attrs["userinfo"], &endpoints[1].attrs["userinfo"]), (&json!(true), &json!(false)));
        // The printed line still leads back to its statement.
        let log = of(&s, "log")[0].template.clone().unwrap();
        assert!(match_template(&log, "using https://user:hunter2@db.example").unwrap().1);
    }

    #[test]
    fn matching_runtime_lines_to_templates() {
        assert_eq!(match_template("bad id <*> token=<*>", "bad id 7 token=x"), Some((12, true)));
        // A log prefix added by the runtime still matches, but not as the whole line.
        assert!(!match_template("bad id <*>", "12:00 bad id 7").unwrap().1);
        assert!(match_template("ready", "ready").unwrap().1);
        assert!(!match_template("ready", "ready to go").unwrap().1);
        assert!(match_template("<*>", "anything").is_none());
        assert!(match_template("b <*> aaa", "aaa b x").is_none());
    }
}
