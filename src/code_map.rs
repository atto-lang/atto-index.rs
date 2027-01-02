//! Code map: search, outline, ranked map, two-way relations, trace lookup,
//! feature briefs and "what if" queries over every indexed file.
//!
//! Compiler facts answer first where they exist (`basis: "compiler"`). The
//! rest is read from source tokens and matched by name (`basis: "source"`),
//! which is what keeps rejected files searchable. See `docs/CODE_MAP_V1.md`.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::code_scan::{clip, is_type, scan, words};
use crate::query::Index;
use crate::store::Store;
use crate::{err, Result};

/// Bump when extraction changes; `backfill` rescans units from older versions.
pub const EXTRACTOR: i64 = 2;
mod about;
pub use about::{about, identity};

const MAX_LINE: usize = 240;
/// Names declared in more places than this carry no usable link by themselves.
const MAX_HOMONYMS: usize = 6;
/// Declarations one relation query expands.
const MAX_TARGETS: usize = 50;

fn is_test(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let stem = parts.next().unwrap_or("").trim_end_matches(".atto");
    stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with(".test")
        || parts.any(|d| matches!(d, "test" | "tests" | "__tests__"))
}

/// Replace one unit's rows. Runs in the transaction that replaces its facts.
pub(crate) fn index_unit(tx: &Transaction<'_>, unit: i64, path: &str, source: Option<&str>) -> Result<()> {
    for table in ["code_scans_v1", "code_symbols_v1", "code_links_v1", "code_uses_v1"] {
        tx.execute(&format!("DELETE FROM {table} WHERE unit_id=?1"), [unit]).map_err(err)?;
    }
    let Some(source) = source else { return Ok(()) };
    let s = scan(source);
    tx.prepare_cached("INSERT INTO code_scans_v1 VALUES(?1,?2,?3,?4)")
        .and_then(|mut q| q.execute(params![unit, EXTRACTOR, is_test(path), s.problem]))
        .map_err(err)?;
    tx.prepare_cached("INSERT INTO code_text_v1(rowid,source) VALUES(?1,?2)")
        .and_then(|mut q| q.execute(params![unit, source]))
        .map_err(err)?;
    let mut symbol = tx
        .prepare_cached(
            "INSERT INTO code_symbols_v1(unit_id,ordinal,parent,kind,name,qname,visibility,signature,doc,line,col,end_line)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        )
        .map_err(err)?;
    let mut names = tx
        .prepare_cached("INSERT INTO code_names_v1(rowid,words,signature,doc) VALUES(?1,?2,?3,?4)")
        .map_err(err)?;
    for (i, x) in s.symbols.iter().enumerate() {
        symbol
            .execute(params![
                unit, i as i64, x.parent.map(|p| p as i64), x.kind, x.name, x.qname, x.visibility,
                x.signature, x.doc, x.line, x.col, x.end_line
            ])
            .map_err(err)?;
        let split = format!("{} {}", x.name, words(&x.qname).join(" "));
        names
            .execute(params![tx.last_insert_rowid(), split, words(&x.signature).join(" "), x.doc])
            .map_err(err)?;
    }
    let mut link = tx
        .prepare_cached("INSERT INTO code_links_v1 VALUES(?1,?2,?3,?4,?5,?6)")
        .map_err(err)?;
    for l in &s.links {
        link.execute(params![unit, l.symbol.map(|p| p as i64), l.rel, l.target, l.names, l.line])
            .map_err(err)?;
    }
    let mut used = tx
        .prepare_cached("INSERT INTO code_uses_v1 VALUES(?1,?2,?3,?4,?5,?6)")
        .map_err(err)?;
    for u in &s.uses {
        used.execute(params![unit, u.symbol.map(|p| p as i64), u.name, u.kind, u.n, u.line])
            .map_err(err)?;
    }
    Ok(())
}

/// Scan units indexed before this layer existed. Facts and generation stay.
pub(crate) fn backfill(store: &mut Store) -> Result<usize> {
    let tx = store
        .conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let stale: Vec<(i64, String)> = rows(
        &tx,
        "SELECT u.id, u.path FROM units u LEFT JOIN code_scans_v1 s ON s.unit_id=u.id
         WHERE u.source IS NOT NULL AND (s.extractor IS NULL OR s.extractor<>?1)",
        [EXTRACTOR],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    for (id, path) in &stale {
        let source: Option<String> = tx
            .query_row("SELECT source FROM units WHERE id=?1", [id], |r| r.get(0))
            .map_err(err)?;
        index_unit(&tx, *id, path, source.as_deref())?;
    }
    tx.commit().map_err(err)?;
    Ok(stale.len())
}

fn rows<T, P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    p: P,
    f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut st = conn.prepare_cached(sql).map_err(err)?;
    let out = st.query_map(p, f).map_err(err)?;
    out.collect::<rusqlite::Result<_>>().map_err(err)
}

#[derive(Debug, Clone)]
struct Sym {
    unit_id: i64,
    ordinal: i64,
    parent: Option<i64>,
    path: String,
    kind: String,
    name: String,
    qname: String,
    visibility: String,
    signature: String,
    doc: String,
    line: i64,
    end_line: i64,
    test: bool,
}

const SYM: &str = "SELECT s.unit_id,s.ordinal,s.parent,u.path,s.kind,s.name,s.qname,s.visibility,s.signature,s.doc,s.line,s.end_line,c.is_test
    FROM code_symbols_v1 s JOIN units u ON u.id=s.unit_id JOIN code_scans_v1 c ON c.unit_id=s.unit_id";

fn sym(r: &rusqlite::Row<'_>) -> rusqlite::Result<Sym> {
    Ok(Sym {
        unit_id: r.get(0)?,
        ordinal: r.get(1)?,
        parent: r.get(2)?,
        path: r.get(3)?,
        kind: r.get(4)?,
        name: r.get(5)?,
        qname: r.get(6)?,
        visibility: r.get(7)?,
        signature: r.get(8)?,
        doc: r.get(9)?,
        line: r.get(10)?,
        end_line: r.get(11)?,
        test: r.get(12)?,
    })
}

impl Sym {
    fn at(&self) -> String {
        format!("{}:{}", self.path, self.line)
    }
    fn brief(&self) -> Value {
        json!({"symbol": self.qname, "kind": self.kind, "at": self.at()})
    }
    fn full(&self) -> Value {
        let mut v = json!({"symbol": self.qname, "kind": self.kind, "at": self.at(),
            "end_line": self.end_line, "signature": self.signature});
        if !self.doc.is_empty() {
            v["doc"] = json!(clip(&self.doc, MAX_LINE));
        }
        if !self.visibility.is_empty() {
            v["visibility"] = json!(self.visibility);
        }
        if self.test {
            v["test"] = json!(true);
        }
        v
    }
    fn callable(&self) -> bool {
        matches!(self.kind.as_str(), "function" | "method")
    }
}

/// What the answer covers, attached to every response.
fn coverage(ix: &Index<'_>) -> Result<Value> {
    let (units, scanned, rejected, damaged): (i64, i64, i64, i64) = ix
        .conn
        .query_row(
            "SELECT count(*), count(c.unit_id), total(u.outcome<>'accepted'), count(c.problem)
             FROM units u LEFT JOIN code_scans_v1 c ON c.unit_id=u.id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, f64>(2)? as i64, r.get(3)?)),
        )
        .map_err(err)?;
    Ok(json!({"files": units, "scanned": scanned, "rejected_by_compiler": rejected,
        "scan_problems": damaged, "complete": units == scanned && damaged == 0}))
}

fn finish(ix: &Index<'_>, mut v: Value) -> Result<Value> {
    v["coverage"] = coverage(ix)?;
    v["snapshot"] = ix.snapshot()?;
    Ok(v)
}

/// Declarations matching `file.atto:LINE`, a qualified name, or a name.
fn find(ix: &Index<'_>, target: &str) -> Result<Vec<Sym>> {
    let target = target.trim();
    if let Some((path, line)) = target.rsplit_once(".atto:") {
        let line: i64 = line.split(':').next().unwrap_or("").parse().map_err(|_| "invalid source line")?;
        let unit = match_path(ix, &format!("{path}.atto"))?;
        let [unit] = unit.as_slice() else {
            return Err(format!("{path}.atto matches {} indexed files", unit.len()));
        };
        return Ok(enclosing(ix, unit.0, line)?.into_iter().collect());
    }
    // Compiler spellings: `unit::qname/arity`.
    let (unit, name) = target.split_once("::").map_or((None, target), |(u, n)| (Some(u), n));
    let name = name
        .rsplit_once('/')
        .filter(|(_, a)| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()))
        .map_or(name, |(n, _)| n);
    let last = name.rsplit('.').next().unwrap_or(name);
    let mut found = rows(ix.conn, &format!("{SYM} WHERE s.name=?1 ORDER BY c.is_test, u.path, s.line LIMIT 2000"), [last], sym)?;
    if let Some(unit) = unit {
        found.retain(|s| s.path == unit);
    }
    if name.contains('.') {
        let suffix = format!(".{name}");
        found.retain(|s| s.qname == name || s.qname.ends_with(&suffix));
    }
    Ok(found)
}

fn find_some(ix: &Index<'_>, target: &str) -> Result<Vec<Sym>> {
    let found = find(ix, target)?;
    if found.is_empty() {
        return Err(format!("no declaration matches '{target}'; try atto_index_search with mode symbol"));
    }
    Ok(found)
}

/// As `find_some`, refusing a name too common for a list of its uses to help.
fn find_few(ix: &Index<'_>, target: &str) -> Result<Vec<Sym>> {
    let found = find_some(ix, target)?;
    if found.len() > MAX_TARGETS {
        let some: Vec<String> = found.iter().take(3).map(Sym::at).collect();
        return Err(format!("'{target}' is declared in {} places; name one, such as {}", found.len(), some.join(", ")));
    }
    Ok(found)
}

fn enclosing(ix: &Index<'_>, unit: i64, line: i64) -> Result<Option<Sym>> {
    Ok(rows(
        ix.conn,
        &format!("{SYM} WHERE s.unit_id=?1 AND s.line<=?2 AND s.end_line>=?2 ORDER BY s.line DESC, s.ordinal DESC LIMIT 1"),
        [unit, line],
        sym,
    )?
    .pop())
}

/// Indexed files whose path is `p` or ends with it.
fn match_path(ix: &Index<'_>, p: &str) -> Result<Vec<(i64, String)>> {
    let p = p.trim_start_matches("./");
    let all = units(ix)?;
    if let Some(exact) = all.iter().find(|u| u.1 == p) {
        return Ok(vec![exact.clone()]);
    }
    // An absolute path from a trace ends with the indexed path.
    let (tail, whole) = (format!("/{p}"), p);
    Ok(all
        .into_iter()
        .filter(|u| u.1.ends_with(&tail) || whole.ends_with(&format!("/{}", u.1)))
        .collect())
}

fn units(ix: &Index<'_>) -> Result<Vec<(i64, String)>> {
    rows(ix.conn, "SELECT id, path FROM units ORDER BY path", [], |r| Ok((r.get(0)?, r.get(1)?)))
}

// ---------------------------------------------------------------- search

/// FTS expression selecting files that may contain one of `literals`.
fn trigram_filter(literals: &[String]) -> Option<String> {
    let mut any = BTreeSet::new();
    for l in literals {
        let c: Vec<char> = l.chars().collect();
        if c.len() < 3 {
            return None;
        }
        let all: BTreeSet<String> = c
            .windows(3)
            .take(64)
            .map(|w| format!("\"{}\"", w.iter().collect::<String>().to_ascii_lowercase().replace('"', "\"\"")))
            .collect();
        any.insert(format!("({})", all.into_iter().collect::<Vec<_>>().join(" AND ")));
    }
    (!any.is_empty() && any.len() <= 64).then(|| any.into_iter().collect::<Vec<_>>().join(" OR "))
}

/// Literals of which every match of `pattern` must contain at least one.
fn required_literals(pattern: &str) -> Vec<String> {
    use regex_syntax::hir::literal::{ExtractKind, Extractor};
    let Ok(hir) = regex_syntax::parse(pattern) else { return Vec::new() };
    for kind in [ExtractKind::Prefix, ExtractKind::Suffix] {
        let seq = Extractor::new().kind(kind).extract(&hir);
        let texts: Option<Vec<String>> = seq
            .literals()
            .unwrap_or_default()
            .iter()
            .map(|l| std::str::from_utf8(l.as_bytes()).ok().map(str::to_string))
            .collect();
        if let Some(texts) = texts.filter(|t| !t.is_empty() && t.iter().all(|l| l.chars().count() >= 3)) {
            return texts;
        }
    }
    Vec::new()
}

pub struct Search<'a> {
    pub query: &'a str,
    pub mode: &'a str,
    pub path: Option<&'a str>,
    pub limit: usize,
}

pub fn search(ix: &Index<'_>, q: &Search<'_>) -> Result<Value> {
    if q.query.trim().is_empty() || q.query.len() > 4096 {
        return Err("search query must be 1 to 4096 bytes".into());
    }
    match q.mode {
        "text" | "regex" => search_text(ix, q),
        "symbol" => {
            let hits = symbol_hits(ix, q.query, q.path, q.limit)?;
            finish(ix, json!({"mode": "symbol", "matches": hits.iter().map(|(s, score, _)| {
                let mut v = s.full();
                v["score"] = json!((score * 100.0).round() / 100.0);
                v
            }).collect::<Vec<_>>(), "basis": "source"}))
        }
        "signature" => search_signature(ix, q),
        other => Err(format!("unknown search mode '{other}': use text, regex, symbol or signature")),
    }
}

fn search_text(ix: &Index<'_>, q: &Search<'_>) -> Result<Value> {
    // Smart case, as in ripgrep: any capital makes the search case-sensitive.
    let literal = q.mode == "text";
    let pattern = if literal { regex::escape(q.query) } else { q.query.to_string() };
    let sensitive = q.query.chars().any(char::is_uppercase);
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!sensitive)
        .multi_line(true)
        .size_limit(4 << 20)
        .build()
        .map_err(err)?;
    let literals = if literal { vec![q.query.to_string()] } else { required_literals(&pattern) };
    let filter = trigram_filter(&literals);
    let candidates: Vec<(i64, String)> = match &filter {
        Some(f) => rows(
            ix.conn,
            "SELECT id, path FROM units WHERE id IN (SELECT rowid FROM code_text_v1 WHERE code_text_v1 MATCH ?1) ORDER BY path",
            [f],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?,
        None => units(ix)?,
    };
    let (mut out, mut total, mut files, mut read) = (Vec::new(), 0usize, 0usize, 0usize);
    for (unit, path) in candidates.iter().filter(|c| q.path.is_none_or(|p| c.1.contains(p))) {
        crate::query_budget::check()?;
        read += 1;
        let source: Option<String> = ix
            .conn
            .query_row("SELECT source FROM units WHERE id=?1", [unit], |r| r.get(0))
            .map_err(err)?;
        let source = source.unwrap_or_default();
        let (mut line, mut from, mut hit, mut last) = (1i64, 0usize, false, 0i64);
        for m in re.find_iter(&source) {
            line += source[from..m.start()].matches('\n').count() as i64;
            from = m.start();
            hit = true;
            // One result per line, like grep.
            if line == last {
                continue;
            }
            last = line;
            total += 1;
            if out.len() < q.limit {
                let start = source[..from].rfind('\n').map_or(0, |n| n + 1);
                let end = source[from..].find('\n').map_or(source.len(), |n| from + n);
                let mut v = json!({"at": format!("{path}:{line}"), "text": clip(source[start..end].trim(), MAX_LINE)});
                if let Some(s) = enclosing(ix, *unit, line)? {
                    v["in"] = json!(s.qname);
                }
                out.push(v);
            }
        }
        files += usize::from(hit);
    }
    finish(ix, json!({"mode": q.mode, "matches": out, "matching_lines": total, "matching_files": files,
        "truncated": total > out.len(), "files_read": read, "narrowed_by_index": filter.is_some(),
        "case_sensitive": sensitive, "basis": "source"}))
}

const STOP: &[&str] = &[
    "a", "an", "the", "to", "of", "in", "on", "for", "and", "or", "is", "are", "be", "it", "we", "i", "with",
    "where", "what", "which", "how", "do", "does", "that", "this", "when", "from", "by", "as", "at", "add",
    "new", "should", "can", "so", "if", "not", "make", "need", "want", "please", "fix", "implement", "support",
];

fn terms(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()) {
        for w in words(raw) {
            if w.len() > 1 && !STOP.contains(&w.as_str()) && !out.contains(&w) {
                out.push(w);
            }
        }
    }
    out.truncate(32);
    out
}

/// Declarations ranked by BM25 over split names (heaviest), docs and
/// signatures, with bonuses for exact names and matching more of the query.
fn symbol_hits(ix: &Index<'_>, query: &str, path: Option<&str>, limit: usize) -> Result<Vec<(Sym, f64, Vec<String>)>> {
    let terms = terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let expr = terms.iter().map(|t| format!("\"{t}\"*")).collect::<Vec<_>>().join(" OR ");
    let found: Vec<(Sym, f64)> = rows(
        ix.conn,
        &format!("WITH hit(id, rank) AS (SELECT rowid, bm25(code_names_v1, 8.0, 1.0, 2.0) FROM code_names_v1
                  WHERE code_names_v1 MATCH ?1 ORDER BY 2 LIMIT 800)
                  {}, hit.rank FROM hit JOIN code_symbols_v1 s ON s.id=hit.id {}",
            SYM.split_once("\n").map_or(SYM, |x| x.0),
            "JOIN units u ON u.id=s.unit_id JOIN code_scans_v1 c ON c.unit_id=s.unit_id"),
        [&expr],
        |r| Ok((sym(r)?, r.get::<_, f64>(13)?)),
    )?;
    let wanted: String = query.trim().to_lowercase();
    let mut out: Vec<(Sym, f64, Vec<String>)> = found
        .into_iter()
        .filter(|(s, _)| path.is_none_or(|p| s.path.contains(p)))
        .map(|(s, rank)| {
            let have: Vec<String> = words(&s.qname);
            let text = format!("{} {}", s.doc.to_lowercase(), s.signature.to_lowercase());
            let hit: Vec<String> = terms
                .iter()
                .filter(|t| have.iter().any(|w| w.starts_with(t.as_str()) || (w.len() > 3 && t.starts_with(w.as_str()))) || text.contains(t.as_str()))
                .cloned()
                .collect();
            let mut score = -rank * (0.4 + hit.len() as f64 / terms.len() as f64);
            if s.qname.to_lowercase() == wanted || s.name.to_lowercase() == wanted {
                score += 50.0;
            }
            if matches!(s.kind.as_str(), "field" | "constant" | "variant") {
                score *= 0.6;
            }
            if s.test {
                score *= 0.5;
            }
            (s, score, hit)
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.at().cmp(&b.0.at())));
    out.truncate(limit);
    Ok(out)
}

/// `(parameter types, return type)` of a declaration header, lower-cased.
/// Accepts `int x`, `x: int`, and both `): T` and `) -> T`.
fn shape(signature: &str) -> Option<(Vec<String>, String)> {
    let open = signature.find('(')?;
    let mut depth = 0i32;
    let mut close = None;
    let mut cuts = vec![open + 1];
    let b = signature.as_bytes();
    for (i, c) in signature.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '(' | '[' | '<' => depth += 1,
            '>' if i > 0 && b[i - 1] == b'-' => {}
            ')' | ']' | '>' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => cuts.push(i + 1),
            _ => {}
        }
    }
    let close = close?;
    cuts.push(close + 1);
    let squash = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
    let params = cuts
        .windows(2)
        .map(|w| signature[w[0]..w[1] - 1].trim())
        .filter(|p| !p.is_empty() && !p.split_whitespace().any(|w| w == "self" || w == "self:"))
        .map(|p| {
            let p = p.split_once('=').map_or(p, |x| x.0).trim();
            if let Some((_, ty)) = p.split_once(": ") {
                return squash(ty);
            }
            let p = p.trim_start_matches("borrow ").trim_start_matches("mut ").trim_start_matches("take ").trim_start_matches("byval ");
            squash(p.rsplit_once(' ').map_or(p, |x| x.0))
        })
        .collect();
    let ret = signature[close + 1..].trim().trim_start_matches("->").trim_start_matches(':');
    Some((params, squash(ret)))
}

/// Type-directed search: `(int, string) -> bool`, `_` matches any type.
fn search_signature(ix: &Index<'_>, q: &Search<'_>) -> Result<Value> {
    let (want, ret) = shape(q.query).ok_or("signature search expects a shape such as (int, string) -> bool")?;
    // `shape` drops the parameter name; a bare type has none.
    let same = |a: &str, b: &str| a == "_" || a.is_empty() || a == b;
    let all = rows(
        ix.conn,
        &format!("{SYM} WHERE s.kind IN ('function','method') ORDER BY c.is_test, u.path, s.line"),
        [],
        sym,
    )?;
    let mut hits: Vec<(u8, Sym)> = Vec::new();
    for s in all.into_iter().filter(|s| q.path.is_none_or(|p| s.path.contains(p))) {
        let Some((have, r)) = shape(&s.signature) else { continue };
        if !same(&ret, &r) || have.len() != want.len() {
            continue;
        }
        if want.iter().zip(&have).all(|(a, b)| same(a, b)) {
            hits.push((0, s));
            continue;
        }
        let mut left = have.clone();
        if want.iter().all(|a| left.iter().position(|b| same(a, b)).map(|i| left.remove(i)).is_some()) {
            hits.push((1, s));
        }
    }
    hits.sort_by_key(|h| h.0);
    let total = hits.len();
    finish(ix, json!({"mode": "signature", "parameters": want, "returns": ret,
        "matches": hits.iter().take(q.limit).map(|(o, s)| {
            let mut v = s.full();
            v["parameter_order"] = json!(if *o == 0 { "same" } else { "different" });
            v
        }).collect::<Vec<_>>(), "total": total, "truncated": total > q.limit, "basis": "source"}))
}

// --------------------------------------------------------------- outline

pub fn outline(ix: &Index<'_>, path: Option<&str>, limit: usize) -> Result<Value> {
    let wanted = path.unwrap_or("").trim_start_matches("./").trim_matches('/');
    let wanted = if wanted == "." { "" } else { wanted };
    if wanted.ends_with(".atto") {
        let files = match_path(ix, wanted)?;
        let [(unit, path)] = files.as_slice() else {
            return Err(format!("{wanted} matches {} indexed files", files.len()));
        };
        let all = rows(ix.conn, &format!("{SYM} WHERE s.unit_id=?1 ORDER BY s.ordinal"), [unit], sym)?;
        let imports = rows(
            ix.conn,
            "SELECT target FROM code_links_v1 WHERE unit_id=?1 AND rel='imports' ORDER BY line",
            [unit],
            |r| r.get::<_, String>(0),
        )?;
        let depth: HashMap<i64, usize> = all.iter().fold(HashMap::new(), |mut d, s| {
            let n = s.parent.and_then(|p| d.get(&p).copied()).map_or(0, |n: usize| n + 1);
            d.insert(s.ordinal, n);
            d
        });
        let lines: Vec<String> = all
            .iter()
            .take(limit)
            .map(|s| format!("{}{}-{} {}", "  ".repeat(depth[&s.ordinal]), s.line, s.end_line, s.signature))
            .collect();
        let (outcome, diagnostic): (String, Option<String>) = ix
            .conn
            .query_row("SELECT outcome, diagnostic FROM units WHERE id=?1", [unit], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?;
        return finish(ix, json!({"file": path, "imports": imports, "outline": lines, "truncated": all.len() > limit,
            "compiler": outcome, "diagnostic": diagnostic.and_then(|d| serde_json::from_str::<Value>(&d).ok()), "basis": "source"}));
    }
    let prefix = if wanted.is_empty() { String::new() } else { format!("{wanted}/") };
    let counts: Vec<(String, i64, i64, bool, String)> = rows(
        ix.conn,
        "SELECT u.path, u.lines, (SELECT count(*) FROM code_symbols_v1 s WHERE s.unit_id=u.id), coalesce(c.is_test,0), u.outcome
         FROM units u LEFT JOIN code_scans_v1 c ON c.unit_id=u.id ORDER BY u.path",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let mut dirs: BTreeMap<String, [i64; 5]> = BTreeMap::new();
    let mut files = Vec::new();
    for (p, lines, symbols, test, outcome) in &counts {
        let Some(rest) = p.strip_prefix(&prefix) else { continue };
        if let Some((dir, _)) = rest.split_once('/') {
            let d = dirs.entry(format!("{prefix}{dir}/")).or_default();
            for (slot, n) in d.iter_mut().zip([1, *lines, *symbols, i64::from(*test), i64::from(outcome != "accepted")]) {
                *slot += n;
            }
        } else {
            files.push(json!({"file": p, "lines": lines, "symbols": symbols, "compiler": outcome}));
        }
    }
    if files.is_empty() && dirs.is_empty() {
        return Err(format!("no indexed files under '{wanted}'"));
    }
    let truncated = files.len() > limit;
    files.truncate(limit);
    finish(ix, json!({"directory": if wanted.is_empty() { "." } else { wanted },
        "directories": dirs.iter().map(|(d, n)| json!({"directory": d, "files": n[0], "lines": n[1], "symbols": n[2],
            "test_files": n[3], "rejected_by_compiler": n[4]})).collect::<Vec<_>>(),
        "files": files, "truncated": truncated, "basis": "source"}))
}

// ----------------------------------------------------------------- graph

/// Resolve an import path as written in `from` to an indexed file.
fn resolve_import(paths: &HashMap<&str, usize>, from: &str, target: &str) -> Option<usize> {
    let file = |p: &str| if p.ends_with(".atto") { p.to_string() } else { format!("{p}.atto") };
    if target.starts_with('.') {
        let mut dir: Vec<&str> = from.split('/').collect();
        dir.pop();
        for part in target.split('/') {
            match part {
                "." | "" => {}
                ".." => {
                    dir.pop()?;
                }
                p => dir.push(p),
            }
        }
        return paths.get(file(&dir.join("/")).as_str()).copied();
    }
    // `+src/x` is package-relative and a bare path may be too: the package
    // root is the nearest ancestor under which the file exists.
    let rel = file(target.trim_start_matches('+'));
    let mut dir = from;
    while let Some((up, _)) = dir.rsplit_once('/') {
        if let Some(i) = paths.get(format!("{up}/{rel}").as_str()) {
            return Some(*i);
        }
        dir = up;
    }
    paths.get(rel.as_str()).copied()
}

/// Every declaration, linked by the names each one uses. A ranking aid and a
/// fallback for rejected files, not a call graph.
struct Graph {
    syms: Vec<Sym>,
    /// (used symbol, weight, line of first use)
    out: Vec<Vec<(usize, f64, i64)>>,
}

impl Graph {
    fn load(ix: &Index<'_>) -> Result<Graph> {
        let units = units(ix)?;
        let index: HashMap<i64, usize> = units.iter().enumerate().map(|(i, u)| (u.0, i)).collect();
        let paths: HashMap<&str, usize> = units.iter().enumerate().map(|(i, u)| (u.1.as_str(), i)).collect();
        let mut imports: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); units.len()];
        for (unit, target) in rows(
            ix.conn,
            "SELECT unit_id, target FROM code_links_v1 WHERE rel='imports'",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )? {
            let u = index[&unit];
            imports[u].extend(resolve_import(&paths, &units[u].1, &target));
        }
        let syms = rows(ix.conn, &format!("{SYM} ORDER BY s.unit_id, s.ordinal"), [], sym)?;
        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut by_key: HashMap<(i64, i64), usize> = HashMap::new();
        for (i, s) in syms.iter().enumerate() {
            by_key.insert((s.unit_id, s.ordinal), i);
            if !matches!(s.kind.as_str(), "field" | "impl") {
                by_name.entry(&s.name).or_default().push(i);
            }
        }
        let mut out = vec![Vec::new(); syms.len()];
        let mut st = ix
            .conn
            .prepare_cached("SELECT unit_id, ordinal, name, n, line FROM code_uses_v1 WHERE ordinal IS NOT NULL")
            .map_err(err)?;
        let mut q = st.query([]).map_err(err)?;
        while let Some(r) = q.next().map_err(err)? {
            let name = r.get_ref(2).map_err(err)?.as_str().map_err(err)?;
            let Some(defs) = by_name.get(name) else { continue };
            let unit: i64 = r.get(0).map_err(err)?;
            let from = by_key[&(unit, r.get(1).map_err(err)?)];
            let pick = |keep: &dyn Fn(&Sym) -> bool| -> Vec<usize> {
                defs.iter().copied().filter(|d| *d != from && keep(&syms[*d])).collect()
            };
            let mut to = pick(&|s| s.unit_id == unit);
            if to.is_empty() {
                to = pick(&|s| imports[index[&unit]].contains(&index[&s.unit_id]));
            }
            if to.is_empty() && defs.len() <= MAX_HOMONYMS {
                to = pick(&|_| true);
            }
            let (n, line): (i64, i64) = (r.get(3).map_err(err)?, r.get(4).map_err(err)?);
            let w = (n as f64).sqrt() / to.len().max(1) as f64;
            out[from].extend(to.into_iter().map(|t| (t, w, line)));
        }
        Ok(Graph { syms, out })
    }

    /// PageRank; `seed` restarts there instead of everywhere.
    fn rank(&self, seed: &[usize]) -> Vec<f64> {
        let n = self.syms.len();
        let mut base = vec![0.0; n];
        if seed.is_empty() {
            base.fill(1.0 / n.max(1) as f64);
        } else {
            seed.iter().for_each(|s| base[*s] += 1.0 / seed.len() as f64);
        }
        let sums: Vec<f64> = self.out.iter().map(|o| o.iter().map(|e| e.1).sum()).collect();
        let mut rank = base.clone();
        for _ in 0..25 {
            let mut next = vec![0.0; n];
            let mut lost = 0.0;
            for i in 0..n {
                if sums[i] == 0.0 {
                    lost += rank[i];
                    continue;
                }
                for (t, w, _) in &self.out[i] {
                    next[*t] += rank[i] * w / sums[i];
                }
            }
            for i in 0..n {
                next[i] = 0.15 * base[i] + 0.85 * (next[i] + lost * base[i]);
            }
            rank = next;
        }
        rank
    }

    fn position(&self, s: &Sym) -> Option<usize> {
        self.syms.iter().position(|x| x.unit_id == s.unit_id && x.ordinal == s.ordinal)
    }
}

/// The most depended-on declarations, grouped by file, inside a token budget.
pub fn map(ix: &Index<'_>, focus: Option<&str>, max_tokens: usize) -> Result<Value> {
    let g = Graph::load(ix)?;
    let seed: Vec<usize> = match focus {
        None => Vec::new(),
        Some(f) => {
            let found: Vec<usize> = if f.contains(".atto:") || !(f.contains('/') || f.ends_with(".atto")) {
                find(ix, f)?.iter().filter_map(|s| g.position(s)).collect()
            } else {
                (0..g.syms.len()).filter(|i| g.syms[*i].path.contains(f.trim_start_matches("./"))).collect()
            };
            if found.is_empty() {
                return Err(format!("nothing indexed matches focus '{f}'"));
            }
            found
        }
    };
    let rank = g.rank(&seed);
    let mut order: Vec<usize> = (0..g.syms.len())
        .filter(|i| (!g.syms[*i].test || seed.contains(i)) && !matches!(g.syms[*i].kind.as_str(), "field" | "variant" | "impl"))
        .collect();
    order.sort_by(|a, b| rank[*b].total_cmp(&rank[*a]).then(a.cmp(b)));
    let mut files: BTreeMap<&str, (f64, Vec<usize>)> = BTreeMap::new();
    let (mut spent, mut shown) = (0usize, 0usize);
    for i in &order {
        let s = &g.syms[*i];
        let cost = s.signature.len().min(160) + 12 + if files.contains_key(s.path.as_str()) { 0 } else { s.path.len() + 24 };
        if (spent + cost) / 4 > max_tokens {
            break;
        }
        spent += cost;
        shown += 1;
        let f = files.entry(&s.path).or_default();
        f.0 = f.0.max(rank[*i]);
        f.1.push(*i);
    }
    let mut files: Vec<_> = files.into_iter().collect();
    files.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    let out: Vec<Value> = files
        .into_iter()
        .map(|(path, (_, mut v))| {
            v.sort_by_key(|i| g.syms[*i].line);
            json!({"file": path, "symbols": v.iter().map(|i| format!("{}: {}", g.syms[*i].line, clip(&g.syms[*i].signature, 160))).collect::<Vec<_>>()})
        })
        .collect();
    finish(ix, json!({"focus": focus, "files": out, "shown": shown, "candidates": order.len(), "basis": "source",
        "note": "ranked by how much other declarations depend on each one, matched by name; tests are left out"}))
}

// ------------------------------------------------------------- relations

/// (name, forward, reverse, basis)
const RELATIONS: &[(&str, &str, &str, &str)] = &[
    ("calls", "function to what it calls", "function to its callers", "compiler, then source for rejected files"),
    ("types", "declaration to the types it uses", "type to the declarations using it", "source"),
    ("implements", "type to its bases and interfaces", "interface or base to its implementations", "source"),
    ("imports", "file to the files it imports", "file to the files importing it", "source"),
    ("mutates", "function to the state it writes", "state field to the functions writing it", "compiler"),
    ("effects", "function to its direct effects", "effect (io.write, send, spawn, suspend) to functions", "compiler"),
    ("messages", "actor to the handlers it sends to", "message type or actor to handlers and senders", "compiler and source"),
    ("supervises", "supervisor to the actors it names", "actor to the supervisors naming it", "source"),
    ("tests", "test to the declarations it uses", "declaration to the tests using it", "source"),
    ("diagnostics", "file to its compiler diagnostic", "diagnostic code to files", "compiler"),
    ("deadlocks", "actors that can wait on each other in a cycle (no target)", "same", "compiler and source"),
];
const ELSEWHERE: &[(&str, &str)] = &[
    ("coverage", "atto_index_site_test_evidence and atto_index_coverage_links, with a runtime database attached"),
    ("errors", "atto_index_error_flow, where an error inventory has been published"),
    ("ownership", "atto_index_escape_explain covers escapes; borrows are not in the compiler's facts yet"),
    ("history", "atto-index hist suspects and hist seams"),
    ("contracts, invariants, proofs, performance, backend instructions", "not indexed: no compiler or tool emits them in a form this index accepts"),
];

fn edge(from: &str, to: &str, at: String, basis: &str) -> Value {
    json!({"from": from, "to": to, "at": at, "basis": basis})
}

fn local(key: &str) -> &str {
    key.split_once("::").map_or(key, |k| k.1)
}

pub fn relations(ix: &Index<'_>, relation: Option<&str>, target: Option<&str>, reverse: bool, limit: usize) -> Result<Value> {
    let Some(relation) = relation else {
        return finish(ix, json!({"relations": RELATIONS.iter().map(|(n, f, r, b)| json!({"relation": n, "forward": f, "reverse": r, "basis": b})).collect::<Vec<_>>(),
            "elsewhere": ELSEWHERE.iter().map(|(n, w)| json!({"relation": n, "use": w})).collect::<Vec<_>>()}));
    };
    if !RELATIONS.iter().any(|r| r.0 == relation) {
        let names: Vec<_> = RELATIONS.iter().map(|r| r.0).collect();
        return Err(format!("unknown relation '{relation}': use one of {}", names.join(", ")));
    }
    if relation == "deadlocks" {
        return deadlocks(ix);
    }
    let target = target.ok_or("this relation needs a target")?;
    let (mut edges, mut unresolved) = (Vec::new(), Vec::new());
    match relation {
        "calls" => edges = calls(ix, &find_few(ix, target)?, reverse)?,
        "types" => {
            for s in find_few(ix, target)? {
                if reverse {
                    edges.extend(users(ix, &s, "type")?.into_iter().map(|(u, line)| edge(&u.qname, &s.qname, format!("{}:{line}", u.path), "source")));
                } else {
                    for (name, line) in uses_of(ix, &s, "type")? {
                        edges.push(edge(&s.qname, &name, format!("{}:{line}", s.path), "source"));
                    }
                }
            }
        }
        "implements" => edges = implements(ix, target, reverse)?,
        "imports" => {
            let files = match_path(ix, target)?;
            let [(_, file)] = files.as_slice() else {
                return Err(format!("{target} matches {} indexed files", files.len()));
            };
            for (from, to, raw, line) in import_edges(ix)? {
                let at = format!("{from}:{line}");
                match to {
                    Some(to) if (if reverse { &to } else { &from }) == file => edges.push(edge(&from, &to, at, "source")),
                    None if !reverse && &from == file => unresolved.push(json!({"import": raw, "at": at})),
                    _ => {}
                }
            }
        }
        "mutates" => {
            let sql = "SELECT DISTINCT r.fn, r.field, u.path, r.line FROM field_refs r JOIN units u ON u.id=r.unit_id WHERE r.access='write'";
            for (f, field, path, line) in rows(ix.conn, sql, [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))? {
                let (f, field) = (local(&f), local(&field).trim_start_matches("field:"));
                let side = if reverse { field } else { f.split('/').next().unwrap_or(f) };
                if side == target || side.ends_with(&format!(".{target}")) || side.starts_with(&format!("{target}.")) {
                    edges.push(edge(f, field, format!("{path}:{line}"), "compiler"));
                }
            }
        }
        "effects" => {
            let keys: BTreeSet<String> = if reverse { BTreeSet::new() } else { facts_of(ix, &find_few(ix, target)?)? };
            let sql = "SELECT c.fn, c.callee, c.call_kind, u.path, c.line FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.call_kind NOT IN ('call','value') ORDER BY u.path, c.line";
            for (f, callee, kind, path, line) in rows(ix.conn, sql, [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)))? {
                let effect = if kind == "builtin" { Index::classify_builtin(&callee) } else { kind.as_str() };
                if effect != "pure" && (if reverse { effect.starts_with(target) } else { keys.contains(&f) }) {
                    edges.push(edge(local(&f), &format!("{effect}: {}", local(callee.trim_start_matches("builtin:"))), format!("{path}:{line}"), "compiler"));
                }
            }
        }
        "messages" => edges = messages(ix, target, reverse)?,
        "supervises" => {
            let g = rows(ix.conn, &format!("{SYM} WHERE s.kind IN ('supervisor','actor') ORDER BY u.path, s.line"), [], sym)?;
            let actors: BTreeSet<&str> = g.iter().map(|s| s.name.as_str()).collect();
            for s in g.iter().filter(|s| s.kind == "supervisor") {
                for (name, line) in uses_within(ix, s)? {
                    if actors.contains(name.as_str()) && name != s.name && (if reverse { &name } else { &s.name }) == target {
                        edges.push(edge(&s.qname, &name, format!("{}:{line}", s.path), "source"));
                    }
                }
            }
        }
        "tests" => {
            for s in find_few(ix, target)? {
                if reverse {
                    edges.extend(tests_of(ix, &s)?.into_iter().map(|(u, line)| edge(&u.qname, &s.qname, format!("{}:{line}", u.path), "source")));
                } else if s.test {
                    for kind in ["call", "type"] {
                        edges.extend(uses_of(ix, &s, kind)?.into_iter().map(|(n, line)| edge(&s.qname, &n, format!("{}:{line}", s.path), "source")));
                    }
                }
            }
        }
        _ => {
            for (path, code, message) in diagnostics(ix)? {
                if (reverse && code == target) || (!reverse && path.ends_with(target)) {
                    edges.push(json!({"from": path, "to": code, "message": message, "basis": "compiler"}));
                }
            }
        }
    }
    let total = edges.len();
    edges.truncate(limit);
    finish(ix, json!({"relation": relation, "target": target, "direction": if reverse { "reverse" } else { "forward" },
        "edges": edges, "total": total, "truncated": total > limit, "unresolved": unresolved,
        "note": "basis source means matched by name from source tokens: a candidate, not a resolved fact"}))
}

fn diagnostics(ix: &Index<'_>) -> Result<Vec<(String, String, String)>> {
    Ok(rows(ix.conn, "SELECT path, diagnostic FROM units WHERE diagnostic IS NOT NULL ORDER BY path", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .into_iter()
        .filter_map(|(p, d)| {
            let d: Value = serde_json::from_str(&d).ok()?;
            Some((p, d["code"].as_str()?.to_string(), clip(d["message"].as_str().unwrap_or(""), MAX_LINE)))
        })
        .collect())
}

/// Compiler keys of the functions these declarations correspond to.
fn facts_of(ix: &Index<'_>, syms: &[Sym]) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for s in syms {
        // A declaration may start on an earlier line than its name token.
        out.extend(rows(
            ix.conn,
            "SELECT key FROM functions WHERE unit_id=?1 AND line BETWEEN ?2 AND ?3 AND (qname=?4 OR qname LIKE '%.'||?4)",
            params![s.unit_id, s.line, s.end_line, s.name],
            |r| r.get::<_, String>(0),
        )?);
    }
    Ok(out)
}

/// Names of `kind` used directly inside `s`.
fn uses_of(ix: &Index<'_>, s: &Sym, kind: &str) -> Result<Vec<(String, i64)>> {
    rows(
        ix.conn,
        "SELECT name, line FROM code_uses_v1 WHERE unit_id=?1 AND ordinal=?2 AND kind=?3 ORDER BY line, name",
        params![s.unit_id, s.ordinal, kind],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

/// Type-like names used inside `s` or anything it contains.
fn uses_within(ix: &Index<'_>, s: &Sym) -> Result<Vec<(String, i64)>> {
    rows(
        ix.conn,
        "SELECT x.name, min(x.line) FROM code_uses_v1 x JOIN code_symbols_v1 i ON i.unit_id=x.unit_id AND i.ordinal=x.ordinal
         WHERE x.unit_id=?1 AND x.kind='type' AND i.line>=?2 AND i.end_line<=?3 GROUP BY x.name ORDER BY 2",
        params![s.unit_id, s.line, s.end_line],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

/// Declarations that use the name of `s`. A use in another file counts only
/// when that file does not declare the name itself and, for a name declared in
/// more than `MAX_HOMONYMS` places, when it imports the file `s` is in.
fn users(ix: &Index<'_>, s: &Sym, kind: &str) -> Result<Vec<(Sym, i64)>> {
    let sql = format!(
        "{}, x.line FROM code_uses_v1 x JOIN code_symbols_v1 s ON s.unit_id=x.unit_id AND s.ordinal=x.ordinal
         JOIN units u ON u.id=s.unit_id JOIN code_scans_v1 c ON c.unit_id=s.unit_id
         WHERE x.name=?1 AND x.kind=?2 AND (x.unit_id=?3 OR (
           x.unit_id NOT IN (SELECT d.unit_id FROM code_symbols_v1 d WHERE d.name=?1 AND d.kind=?4)
           AND (?5 OR x.unit_id IN (SELECT l.unit_id FROM code_links_v1 l WHERE l.rel='imports' AND (l.target=?6 OR l.target LIKE '%/'||?6)))))
         ORDER BY c.is_test, u.path, x.line",
        SYM.split_once('\n').map_or(SYM, |x| x.0)
    );
    // A name declared all over the place links across files only by import.
    let homonyms: usize = ix
        .conn
        .query_row("SELECT count(*) FROM code_symbols_v1 WHERE name=?1 AND kind=?2", [&s.name, &s.kind], |r| r.get(0))
        .map_err(err)?;
    let file = s.path.rsplit('/').next().unwrap_or("");
    let stem = file.strip_suffix(".atto").unwrap_or(file);
    let mut out = rows(ix.conn, &sql, params![s.name, kind, s.unit_id, s.kind, homonyms <= MAX_HOMONYMS, stem], |r| Ok((sym(r)?, r.get(13)?)))?;
    out.retain(|(u, _)| !(u.unit_id == s.unit_id && u.ordinal == s.ordinal));
    Ok(out)
}

fn use_kind(s: &Sym) -> &'static str {
    if is_type(&s.kind) || s.name.starts_with(char::is_uppercase) { "type" } else { "call" }
}

fn tests_of(ix: &Index<'_>, s: &Sym) -> Result<Vec<(Sym, i64)>> {
    let mut u = users(ix, s, use_kind(s))?;
    u.retain(|(x, _)| x.test);
    Ok(u)
}

fn calls(ix: &Index<'_>, syms: &[Sym], reverse: bool) -> Result<Vec<Value>> {
    let mut edges = Vec::new();
    let (side, sql) = if reverse {
        ("callee", "SELECT c.fn, c.callee, c.certainty, u.path, c.line FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee=?1 ORDER BY u.path, c.line")
    } else {
        ("fn", "SELECT c.fn, c.callee, c.certainty, u.path, c.line FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.fn=?1 ORDER BY c.line, c.col")
    };
    debug_assert!(sql.contains(side));
    for key in facts_of(ix, syms)? {
        for (f, callee, certainty, path, line) in rows(ix.conn, sql, [&key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)))? {
            let mut e = edge(local(&f), local(&callee), format!("{path}:{line}"), "compiler");
            e["certainty"] = json!(certainty);
            edges.push(e);
        }
    }
    for s in syms.iter().filter(|s| s.callable()) {
        if reverse {
            for (u, line) in users(ix, s, "call")? {
                // The compiler already answered for units it accepted, except
                // across files, which facts v1 does not link.
                if u.unit_id != s.unit_id || !accepted(ix, u.unit_id)? {
                    edges.push(edge(&u.qname, &s.qname, format!("{}:{line}", u.path), "source"));
                }
            }
        } else if !accepted(ix, s.unit_id)? {
            edges.extend(uses_of(ix, s, "call")?.into_iter().map(|(n, line)| edge(&s.qname, &n, format!("{}:{line}", s.path), "source")));
        }
    }
    Ok(edges)
}

fn accepted(ix: &Index<'_>, unit: i64) -> Result<bool> {
    ix.conn
        .query_row("SELECT outcome='accepted' FROM units WHERE id=?1", [unit], |r| r.get(0))
        .map_err(err)
}

fn implements(ix: &Index<'_>, target: &str, reverse: bool) -> Result<Vec<Value>> {
    let last = target.rsplit('.').next().unwrap_or(target);
    let filter = if reverse { "l.target=?1" } else { "s.name=?1" };
    Ok(rows(
        ix.conn,
        &format!("SELECT s.qname, l.rel, l.target, u.path, l.line FROM code_links_v1 l JOIN units u ON u.id=l.unit_id
             JOIN code_symbols_v1 s ON s.unit_id=l.unit_id AND s.ordinal=l.ordinal
             WHERE l.rel IN ('extends','implements','extends_type') AND {filter} ORDER BY u.path, l.line"),
        [last],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)),
    )?
    .into_iter()
    .map(|(s, rel, t, path, line)| {
        let mut e = edge(&s, &t, format!("{path}:{line}"), "source");
        e["clause"] = json!(rel);
        e
    })
    .collect())
}

/// `(importing file, imported file if indexed, target as written, line)`
type ImportEdge = (String, Option<String>, String, i64);

fn import_edges(ix: &Index<'_>) -> Result<Vec<ImportEdge>> {
    let units = units(ix)?;
    let paths: HashMap<&str, usize> = units.iter().enumerate().map(|(i, u)| (u.1.as_str(), i)).collect();
    Ok(rows(
        ix.conn,
        "SELECT u.path, l.target, l.line FROM code_links_v1 l JOIN units u ON u.id=l.unit_id WHERE l.rel='imports' ORDER BY u.path, l.line",
        [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
    )?
    .into_iter()
    .map(|(from, target, line)| {
        let to = resolve_import(&paths, &from, &target).map(|i| units[i].1.clone());
        (from, to, target, line)
    })
    .collect())
}

/// Message type named in a handler such as `receive(ActorMail<Work> mail)`.
fn mail_type(signature: &str) -> Option<&str> {
    let rest = &signature[signature.find("ActorMail<")? + 10..];
    let end = rest.rfind('>')?;
    Some(rest[..end].trim())
}

fn messages(ix: &Index<'_>, target: &str, reverse: bool) -> Result<Vec<Value>> {
    let handlers = rows(ix.conn, &format!("{SYM} WHERE s.signature LIKE '%ActorMail<%' ORDER BY u.path, s.line"), [], sym)?;
    let owner = |s: &Sym| s.qname.rsplit_once('.').map_or(s.qname.clone(), |x| x.0.to_string());
    let mut edges = Vec::new();
    let mut seen = BTreeSet::new();
    for h in &handlers {
        let (actor, ty) = (owner(h), mail_type(&h.signature).unwrap_or("unknown"));
        if reverse && (actor == target || ty == target) {
            let mut e = edge(ty, &h.qname, h.at(), "source");
            e["role"] = json!("handler");
            edges.push(e);
            seen.insert(h.qname.clone());
        }
    }
    if reverse {
        for (name, clause, path, line) in rows(
            ix.conn,
            "SELECT s.qname, l.rel, u.path, l.line FROM code_links_v1 l JOIN units u ON u.id=l.unit_id
             JOIN code_symbols_v1 s ON s.unit_id=l.unit_id AND s.ordinal=l.ordinal
             WHERE l.rel IN ('receives','sends') AND l.target=?1 ORDER BY u.path, l.line",
            [target],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)),
        )? {
            let mut e = edge(target, &name, format!("{path}:{line}"), "source");
            e["role"] = json!(if clause == "receives" { "declares it receives" } else { "declares it sends" });
            edges.push(e);
        }
    }
    for (f, callee, path, line) in rows(
        ix.conn,
        "SELECT c.fn, c.callee, u.path, c.line FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.call_kind='send' ORDER BY u.path, c.line",
        [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)),
    )? {
        let to = local(&callee).split('/').next().unwrap_or("");
        let from = local(&f);
        let hit = if reverse {
            seen.contains(to) || to.split('.').next() == Some(target)
        } else {
            from.split(['/', '.']).next() == Some(target)
        };
        if hit {
            let mut e = edge(from, to, format!("{path}:{line}"), "compiler");
            e["role"] = json!("sender");
            edges.push(e);
        }
    }
    Ok(edges)
}

/// Cycles of actors that name each other. When every actor in a cycle has a
/// body that awaits, each can be waiting for the next.
fn deadlocks(ix: &Index<'_>) -> Result<Value> {
    let actors = rows(ix.conn, &format!("{SYM} WHERE s.kind IN ('actor','supervisor') ORDER BY u.path, s.line"), [], sym)?;
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, a) in actors.iter().enumerate() {
        by_name.entry(&a.name).or_default().push(i);
    }
    let mut next: Vec<BTreeSet<usize>> = Vec::new();
    let mut awaits = Vec::new();
    for a in &actors {
        next.push(
            uses_within(ix, a)?
                .iter()
                .filter_map(|(n, _)| by_name.get(n.as_str()))
                .filter_map(|d| {
                    d.iter().find(|i| actors[**i].unit_id == a.unit_id).or(if d.len() == 1 { d.first() } else { None })
                })
                .copied()
                .filter(|i| actors[*i].qname != a.qname)
                .collect(),
        );
        let body = excerpt(ix, a.unit_id, a.line, a.end_line)?;
        awaits.push(scan_words(&body).any(|w| w == "await"));
    }
    let mut cycles = Vec::new();
    for group in components(&next) {
        let waiting = group.iter().all(|i| awaits[*i]);
        cycles.push(json!({"actors": group.iter().map(|i| actors[*i].brief()).collect::<Vec<_>>(),
            "finding": if waiting { "possible_deadlock" } else { "message_cycle" },
            "why": if waiting { "every actor in the cycle awaits something and refers to the next one" }
                   else { "the actors refer to each other, but at least one never awaits" }}));
    }
    cycles.sort_by_key(|c| c["finding"] != "possible_deadlock");
    finish(ix, json!({"relation": "deadlocks", "cycles": cycles, "actors": actors.len(), "basis": "source",
        "note": "a cycle is a place to look, not proof: which call is awaited is not checked, and an actor that waits on its own mailbox is not reported"}))
}

fn scan_words(s: &str) -> impl Iterator<Item = &str> {
    s.lines()
        .map(|l| l.split_once("//").map_or(l, |x| x.0))
        .flat_map(|l| l.split(|c: char| !c.is_alphanumeric() && c != '_'))
}

/// Strongly connected components with more than one member.
fn components(next: &[BTreeSet<usize>]) -> Vec<Vec<usize>> {
    let reach = |from: usize| {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([from]);
        while let Some(i) = queue.pop_front() {
            for t in &next[i] {
                if seen.insert(*t) {
                    queue.push_back(*t);
                }
            }
        }
        seen
    };
    let all: Vec<BTreeSet<usize>> = (0..next.len()).map(reach).collect();
    let mut done: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::new();
    for i in 0..next.len() {
        if done.contains(&i) || !all[i].contains(&i) {
            continue;
        }
        let group: Vec<usize> = all[i].iter().copied().filter(|j| all[*j].contains(&i)).collect();
        done.extend(&group);
        if group.len() > 1 {
            out.push(group);
        }
    }
    out
}

fn excerpt(ix: &Index<'_>, unit: i64, from: i64, to: i64) -> Result<String> {
    let source: Option<String> = ix
        .conn
        .query_row("SELECT source FROM units WHERE id=?1", [unit], |r| r.get(0))
        .optional()
        .map_err(err)?
        .flatten();
    let skip = (from - 1).max(0) as usize;
    let take = (to - from + 1).max(0) as usize;
    Ok(source.unwrap_or_default().lines().skip(skip).take(take).collect::<Vec<_>>().join("\n"))
}

// ---------------------------------------------------------------- locate

/// Tools that print JSON (`atto-borrow-check --format json`, a tool answer)
/// keep the file and the line in separate fields. Write each such object as
/// one `path:line:column: CODE message` line. Anything else stays as it is.
fn findings_as_lines(text: &str) -> Option<String> {
    fn walk(v: &Value, path: Option<&str>, out: &mut Vec<String>) {
        match v {
            Value::Array(a) => a.iter().for_each(|x| walk(x, path, out)),
            Value::Object(o) => {
                let own = ["path", "file", "unit"].iter().find_map(|k| o.get(*k)?.as_str());
                let path = own.filter(|p| p.ends_with(".atto")).or(path);
                let number = |k: &str| o.get(k).and_then(Value::as_u64);
                if let (Some(p), Some(line)) = (path, number("line")) {
                    let column = number("column").or(number("col")).map_or(String::new(), |c| format!(":{c}"));
                    let word = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").replace('\n', " ");
                    out.push(format!("{p}:{line}{column}: {} {}", word("code"), word("message")));
                }
                o.values().for_each(|x| walk(x, path, out));
            }
            // An MCP answer carries its JSON once more as text.
            Value::String(s) if s.starts_with('{') => {
                if let Ok(v) = serde_json::from_str(s) {
                    walk(&v, path, out);
                }
            }
            _ => {}
        }
    }
    let values: Vec<Value> = serde_json::Deserializer::from_str(text).into_iter().collect::<std::result::Result<_, _>>().ok()?;
    let mut out = Vec::new();
    values.iter().filter(|v| v.is_object() || v.is_array()).for_each(|v| walk(v, None, &mut out));
    (!out.is_empty()).then(|| out.join("\n"))
}

/// Map pasted output (a stack trace, compiler errors, a test log) to code.
pub fn locate(ix: &Index<'_>, text: &str, limit: usize) -> Result<Value> {
    if text.len() > 256 * 1024 {
        return Err("paste at most 256 KiB".into());
    }
    let lines = findings_as_lines(text);
    let text = lines.as_deref().unwrap_or(text);
    let place = regex::Regex::new(r"([\w.+@~/\\-]+\.atto)(?::|\()(\d{1,9})(?:[:,]\s*(\d{1,9}))?").map_err(err)?;
    let named = regex::Regex::new(r"\b(?:at|in|fnc|function|method|actor)\s+`?([A-Za-z_]\w*(?:\.\w+)*)").map_err(err)?;
    let code = regex::Regex::new(r"\bE_[A-Z][A-Z0-9_]+\b").map_err(err)?;
    let mut frames: Vec<Value> = Vec::new();
    let mut syms: Vec<Option<Sym>> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut missing = BTreeSet::new();
    for l in text.lines() {
        if frames.len() >= limit {
            break;
        }
        let mut placed = false;
        for c in place.captures_iter(l) {
            placed = true;
            let path = c[1].replace('\\', "/");
            let line: i64 = c[2].parse().map_err(err)?;
            if !seen.insert((path.clone(), line)) {
                continue;
            }
            let files = match_path(ix, &path)?;
            let [(unit, file)] = files.as_slice() else {
                missing.insert(format!("{path} ({} indexed files match)", files.len()));
                continue;
            };
            let s = enclosing(ix, *unit, line)?;
            let at = format!("{file}:{line}");
            let source = excerpt(ix, *unit, line, line)?;
            let mut v = json!({"at": at, "in": s.as_ref().map(|s| &s.qname), "text": clip(source.trim(), MAX_LINE)});
            if source.is_empty() {
                v["warning"] = json!("no such line in the indexed version; the index or the build is out of date");
            } else if accepted(ix, *unit)? {
                if let Some(c) = ix.conditions(&at)?.get("conditions").filter(|c| c.as_array().is_some_and(|c| !c.is_empty())) {
                    v["conditions"] = c.clone();
                }
            }
            frames.push(v);
            syms.push(s);
        }
        if placed {
            continue;
        }
        for c in named.captures_iter(l) {
            // Prose also says "at" and "in": keep only names that are declared.
            let found: Vec<Sym> = find(ix, &c[1])?.into_iter().filter(|s| s.callable() || is_type(&s.kind)).collect();
            if let [s] = found.as_slice() {
                if seen.insert((s.path.clone(), s.line)) {
                    frames.push(json!({"at": s.at(), "in": s.qname, "matched": "name only"}));
                    syms.push(Some(s.clone()));
                }
            }
        }
    }
    // Neighbouring frames in a trace should be a call apart.
    let mut links = Vec::new();
    for w in syms.windows(2) {
        if let [Some(a), Some(b)] = w {
            if a.unit_id == b.unit_id && a.ordinal == b.ordinal {
                continue;
            }
            let uses = |x: &Sym, y: &Sym| -> Result<bool> {
                Ok(uses_of(ix, x, use_kind(y))?.iter().any(|(n, _)| *n == y.name))
            };
            let how = if uses(b, a)? {
                "called_by_next"
            } else if uses(a, b)? {
                "calls_next"
            } else {
                "no_direct_call_found"
            };
            links.push(json!({"frame": a.qname, "next": b.qname, "link": how}));
        }
    }
    let codes: BTreeSet<&str> = code.find_iter(text).map(|m| m.as_str()).collect();
    let known = diagnostics(ix)?;
    let codes: Vec<Value> = codes
        .into_iter()
        .map(|c| {
            let files: Vec<&str> = known.iter().filter(|k| k.1 == c).map(|k| k.0.as_str()).collect();
            json!({"code": c, "rejected_files_with_it": files.len(), "examples": files.iter().take(5).collect::<Vec<_>>()})
        })
        .collect();
    let mut tests = BTreeSet::new();
    for s in syms.iter().flatten() {
        tests.extend(tests_of(ix, s)?.into_iter().map(|(t, _)| t.at()));
    }
    finish(ix, json!({"frames": frames, "links": links, "codes": codes, "not_indexed": missing,
        "tests_to_run": tests.into_iter().take(20).collect::<Vec<_>>(),
        "note": "no_direct_call_found usually means an actor message, a callback or an out-of-date index"}))
}

// ----------------------------------------------------------------- brief

/// Where to start on a task described in words.
pub fn brief(ix: &Index<'_>, task: &str, max_tokens: usize) -> Result<Value> {
    let hits = symbol_hits(ix, task, None, 40)?;
    let all = terms(task);
    let g = Graph::load(ix)?;
    let code: Vec<&(Sym, f64, Vec<String>)> = hits.iter().filter(|h| !h.0.test).collect();
    let covered: BTreeSet<&String> = hits.iter().flat_map(|h| &h.2).collect();
    let seed: Vec<usize> = code.iter().take(8).filter_map(|h| g.position(&h.0)).collect();
    let mut related = Vec::new();
    if !seed.is_empty() {
        let rank = g.rank(&seed);
        let mut order: Vec<usize> = (0..rank.len())
            .filter(|i| rank[*i] > 0.0 && !seed.contains(i) && !g.syms[*i].test && !matches!(g.syms[*i].kind.as_str(), "field" | "variant"))
            .collect();
        order.sort_by(|a, b| rank[*b].total_cmp(&rank[*a]).then(a.cmp(b)));
        related = order.into_iter().take(12).map(|i| g.syms[i].full()).collect();
    }
    let mut files: BTreeMap<&str, f64> = BTreeMap::new();
    for h in &code {
        *files.entry(&h.0.path).or_default() += h.1;
    }
    let mut files: Vec<_> = files.into_iter().collect();
    files.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (mut callers, mut tests, mut examples) = (Vec::new(), BTreeSet::new(), Vec::new());
    for (s, _, _) in code.iter().take(6) {
        let used = users(ix, s, use_kind(s))?;
        callers.push(json!({"symbol": s.qname, "used_by": used.iter().filter(|u| !u.0.test).count()}));
        tests.extend(used.iter().filter(|u| u.0.test).map(|(t, _)| t.at()));
        // Existing implementations of an interface show how to add another.
        if matches!(s.kind.as_str(), "interface" | "trait" | "class") {
            examples.extend(implements(ix, &s.name, true)?);
        }
    }
    let v = json!({"task": clip(task, 400),
        "start_here": code.iter().take(12).map(|h| { let mut v = h.0.full(); v["matched"] = json!(h.2); v }).collect::<Vec<_>>(),
        "likely_files": files.iter().take(8).map(|f| f.0).collect::<Vec<_>>(),
        "related": related, "used_by": callers, "existing_implementations": examples,
        "tests": tests.into_iter().take(20).collect::<Vec<_>>(),
        "words_not_found": all.iter().filter(|t| !covered.contains(t)).collect::<Vec<_>>(),
        "next": "read start_here, then ask atto_index_what_if about anything you will change",
        "note": "words_not_found appear in no declaration name, signature or doc comment: often the part that is new. Matching is by words, not meaning.",
        "basis": "source"});
    finish(ix, crate::query::shrink(v, max_tokens))
}

// --------------------------------------------------------------- what if

const CHANGES: &[&str] = &["remove", "rename", "signature", "suspend", "variant"];

/// What must or may change if `target` is changed. Structure only: it says
/// where to look, not whether the new behaviour is right.
pub fn what_if(ix: &Index<'_>, target: &str, change: &str, limit: usize) -> Result<Value> {
    if !CHANGES.contains(&change) {
        return Err(format!("unknown change '{change}': use {}", CHANGES.join(", ")));
    }
    let mut found = find_some(ix, target)?;
    let s = found.remove(0);
    let others: Vec<Value> = found.iter().take(10).map(Sym::brief).collect();
    let mut must: Vec<Value> = Vec::new();
    let mut may: Vec<Value> = Vec::new();
    let one = std::slice::from_ref(&s);
    let direct = if s.callable() {
        calls(ix, one, true)?
    } else {
        users(ix, &s, use_kind(&s))?
            .into_iter()
            .map(|(u, line)| edge(&u.qname, &s.qname, format!("{}:{line}", u.path), "source"))
            .collect()
    };
    match change {
        "remove" | "rename" | "signature" => {
            must = direct;
            // A method an interface declares has to change in every implementation.
            if let Some((owner, _)) = s.qname.rsplit_once('.') {
                for e in implements(ix, owner, true)? {
                    let name = format!("{}.{}", e["from"].as_str().unwrap_or(""), s.name);
                    must.extend(find(ix, &name)?.iter().map(|m| edge(&m.qname, &s.qname, m.at(), "source")));
                }
            }
            if change != "signature" {
                for (from, to, raw, line) in import_edges(ix)? {
                    let named = to.as_deref() == Some(s.path.as_str())
                        && ix.conn.query_row(
                            "SELECT EXISTS(SELECT 1 FROM code_links_v1 l JOIN units u ON u.id=l.unit_id WHERE u.path=?1 AND l.line=?2 AND ' '||l.names||' ' LIKE '% '||?3||' %')",
                            params![from, line, s.name], |r| r.get::<_, bool>(0)).map_err(err)?;
                    if named {
                        must.push(edge(&from, &raw, format!("{from}:{line}"), "source"));
                    }
                }
                may.extend(implements(ix, &s.name, true)?);
            }
        }
        "suspend" => {
            if !s.callable() {
                return Err("suspend applies to a function or method".into());
            }
            let mut seen = facts_of(ix, one)?;
            if seen.is_empty() {
                return Err(format!("{} has no compiler facts, so its callers' suspend status is unknown", s.qname));
            }
            let mut queue: VecDeque<String> = seen.iter().cloned().collect();
            while let Some(key) = queue.pop_front() {
                for (f, suspends, path, line) in rows(
                    ix.conn,
                    "SELECT DISTINCT f.key, f.suspends, u.path, c.line FROM calls c JOIN functions f ON f.key=c.fn JOIN units u ON u.id=f.unit_id WHERE c.callee=?1 AND c.call_kind='call' ORDER BY u.path, c.line",
                    [&key],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)),
                )? {
                    if seen.insert(f.clone()) {
                        let e = edge(local(&f), local(&key), format!("{path}:{line}"), "compiler");
                        if suspends {
                            may.push(e);
                        } else {
                            must.push(e);
                            queue.push_back(f);
                        }
                    }
                }
            }
            may.extend(direct.into_iter().filter(|e| e["basis"] == "source"));
        }
        _ => {
            if s.kind != "enum" {
                return Err("variant applies to an enum".into());
            }
            for (u, line) in users(ix, &s, "type")? {
                let body = excerpt(ix, u.unit_id, u.line, u.end_line)?;
                let e = edge(&u.qname, &s.qname, format!("{}:{line}", u.path), "source");
                if u.callable() && scan_words(&body).any(|w| w == "match" || w == "switch") {
                    let default = body.lines().any(|l| l.trim_start().starts_with("_ ") || l.trim_start().starts_with("default"));
                    if default { may.push(e) } else { must.push(e) }
                }
            }
        }
    }
    let tests: BTreeSet<String> = tests_of(ix, &s)?.into_iter().map(|(t, _)| t.at()).collect();
    let (n_must, n_may) = (must.len(), may.len());
    must.truncate(limit);
    may.truncate(limit);
    finish(ix, json!({"target": s.full(), "change": change, "must_change": must, "may_change": may,
        "must_change_total": n_must, "may_change_total": n_may, "truncated": n_must > limit || n_may > limit,
        "tests_to_run": tests.iter().take(limit).collect::<Vec<_>>(), "public": s.visibility == "public",
        "also_named": others,
        "note": "Structure only. Callers outside the index, calls through function values and behaviour changes are not seen; basis source entries are matched by name. Compile and run the tests to confirm."}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_read_both_parameter_styles() {
        assert_eq!(shape("pub fnc a(borrow Bytes word, string upper): bool"), Some((vec!["bytes".into(), "string".into()], "bool".into())));
        assert_eq!(shape("fnc b(mut self, x: Map<K, V>) -> Result<void, E>"), Some((vec!["map<k,v>".into()], "result<void,e>".into())));
        assert_eq!(shape("(int, _) -> bool"), Some((vec!["int".into(), "_".into()], "bool".into())));
        assert_eq!(shape("fnc c()"), Some((vec![], String::new())));
    }

    #[test]
    fn literals_never_exclude_a_possible_match() {
        assert_eq!(required_literals("fnc \\w+_reply"), ["fnc "]);
        assert_eq!(required_literals("\\w+_reply"), ["_reply"]);
        assert!(required_literals("a.b").is_empty());
        assert!(trigram_filter(&["ab".into()]).is_none());
        assert_eq!(trigram_filter(&["aBcd".into()]).unwrap(), "(\"abc\" AND \"bcd\")");
    }

    #[test]
    fn imports_resolve_relative_and_package_paths() {
        let paths: HashMap<&str, usize> = [("app/src/a/x.atto", 0), ("app/src/y.atto", 1), ("lib/src/y.atto", 2)].into();
        assert_eq!(resolve_import(&paths, "app/src/a/z.atto", "./x"), Some(0));
        assert_eq!(resolve_import(&paths, "app/src/a/z.atto", "../y.atto"), Some(1));
        assert_eq!(resolve_import(&paths, "lib/tests/t.atto", "+src/y"), Some(2));
        assert_eq!(resolve_import(&paths, "app/src/a/z.atto", "std.io"), None);
        assert_eq!(resolve_import(&paths, "y.atto", "../../x"), None);
    }

    #[test]
    fn components_find_cycles_only() {
        let g = |e: &[&[usize]]| e.iter().map(|x| x.iter().copied().collect()).collect::<Vec<BTreeSet<usize>>>();
        assert_eq!(components(&g(&[&[1], &[2], &[0], &[0]])), [vec![0, 1, 2]]);
        assert!(components(&g(&[&[1], &[2], &[]])).is_empty());
    }
}
