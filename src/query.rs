//! Query engine over the SQLite store. Every answer is JSON with explicit
//! uncertainty: `coverage` gaps of the functions involved, edge `certainty`,
//! path `feasibility`, `truncated` flags and a `snapshot` (store generation).
//!
//! Status vocabulary (docs/QUERIES.md): EXACT = compiler-resolved fact;
//! MAY = conservative possibility; UNKNOWN = not established. Paths are
//! `structural` (exists in the call graph + guards) unless a syntactic
//! contradiction among their conditions marks them `contradictory`. No path
//! is ever reported as proven feasible by this engine.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, ToSql};
use serde_json::{json, Map, Value};

use crate::{err, Result};

pub struct Index<'a> {
    pub conn: &'a Connection,
}

type Row = Map<String, Value>;

// Per-statement materialization admission. The charge is a conservative
// logical payload allowance, not a measurement of allocator or SQLite memory.
const MAX_MATERIALIZED_ROWS: usize = 16_384;
const MAX_MATERIALIZED_COLUMNS: usize = 256;
const MAX_CELL_BYTES: usize = 1024 * 1024;
const MAX_MATERIALIZED_CHARGE: usize = 8 * 1024 * 1024;

fn charge(used: usize, cost: usize, cap: usize) -> Result<usize> {
    let remaining = cap.checked_sub(used).ok_or("index materialization budget exhausted")?;
    if cost > remaining {
        return Err("index materialization budget exhausted".into());
    }
    used.checked_add(cost).ok_or_else(|| "index materialization budget exhausted".into())
}

// A synchronous typed request may execute many statements. Charge copied
// rows cumulatively across those statements. This scope is thread-local,
// never shared between concurrent requests, and cannot be nested.
const MAX_REQUEST_MATERIALIZATION_CHARGE: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
enum MaterializationScope {
    Inactive,
    Active(usize),
    Exhausted,
}

thread_local! {
    static MATERIALIZATION_SCOPE: std::cell::Cell<MaterializationScope> =
        const { std::cell::Cell::new(MaterializationScope::Inactive) };
}

struct ResetMaterialization;
impl Drop for ResetMaterialization {
    fn drop(&mut self) {
        MATERIALIZATION_SCOPE.with(|scope| scope.set(MaterializationScope::Inactive));
    }
}

fn scoped_charge(cost: usize) -> Result<()> {
    MATERIALIZATION_SCOPE.with(|scope| match scope.get() {
        MaterializationScope::Inactive => Ok(()),
        MaterializationScope::Exhausted => Err("index request materialization budget exhausted".into()),
        MaterializationScope::Active(remaining) => match remaining.checked_sub(cost) {
            Some(next) => {
                scope.set(MaterializationScope::Active(next));
                Ok(())
            }
            None => {
                scope.set(MaterializationScope::Exhausted);
                Err("index request materialization budget exhausted".into())
            }
        },
    })
}

fn materialization_scope<T>(cap: usize, query: impl FnOnce() -> Result<T>) -> Result<T> {
    MATERIALIZATION_SCOPE.with(|scope| {
        if !matches!(scope.get(), MaterializationScope::Inactive) {
            return Err("nested index materialization budget scope".into());
        }
        scope.set(MaterializationScope::Active(cap));
        Ok::<(), String>(())
    })?;
    let _reset = ResetMaterialization;
    let result = query();
    if MATERIALIZATION_SCOPE.with(|scope| matches!(scope.get(), MaterializationScope::Exhausted)) {
        return Err("index request materialization budget exhausted".into());
    }
    result
}

pub(crate) fn with_materialization_budget<T>(query: impl FnOnce() -> Result<T>) -> Result<T> {
    materialization_scope(MAX_REQUEST_MATERIALIZATION_CHARGE, query)
}

fn preflight_row(
    row: &rusqlite::Row<'_>,
    names: &[String],
    used: &mut usize,
) -> Result<()> {
    let mut next = charge(*used, 64, MAX_MATERIALIZED_CHARGE)?;
    // Preflight every cell before allocating any owned values for this row.
    for (i, name) in names.iter().enumerate() {
        let v = row.get_ref(i).map_err(err)?;
        let payload = match v {
            ValueRef::Text(bytes) => {
                if bytes.len() > MAX_CELL_BYTES {
                    return Err("index cell budget exhausted".into());
                }
                // Lossy UTF-8 conversion can expand an invalid byte to U+FFFD.
                bytes.len().checked_mul(3).ok_or("index cell budget exhausted")?
            }
            _ => 32,
        };
        next = charge(next, 64, MAX_MATERIALIZED_CHARGE)?;
        next = charge(next, name.len(), MAX_MATERIALIZED_CHARGE)?;
        next = charge(next, payload, MAX_MATERIALIZED_CHARGE)?;
    }
    scoped_charge(next - *used)?;
    *used = next;
    Ok(())
}

// Shared typed SQL collection for coverage queries. Preserve the original
// rusqlite type checks and decoding while admitting each row before copying.
pub(crate) fn collect_bounded<T, P: rusqlite::Params>(
    stmt: &mut rusqlite::Statement<'_>,
    params: P,
    mut decode: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    if stmt.column_count() > MAX_MATERIALIZED_COLUMNS {
        return Err("index column budget exhausted".into());
    }
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query(params).map_err(err)?;
    let mut out = Vec::new();
    let mut used = 0;
    while let Some(row) = rows.next().map_err(err)? {
        if out.len() >= MAX_MATERIALIZED_ROWS {
            return Err("index row budget exhausted".into());
        }
        preflight_row(row, &names, &mut used)?;
        out.push(decode(row).map_err(err)?);
    }
    Ok(out)
}

fn materialize_row(
    row: &rusqlite::Row<'_>,
    names: &[String],
    used: &mut usize,
) -> Result<Row> {
    preflight_row(row, names, used)?;
    let mut result = Map::new();
    for (i, name) in names.iter().enumerate() {
        result.insert(name.clone(), to_json(row.get_ref(i).map_err(err)?));
    }
    Ok(result)
}

fn to_json(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => json!(format!("<{} bytes>", b.len())),
    }
}

fn sv<'a>(r: &'a Row, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}
fn iv(r: &Row, k: &str) -> i64 {
    r.get(k).and_then(Value::as_i64).unwrap_or(0)
}

/// `src/a.atto::process/1#x@0` -> `src/a.atto`
pub fn unit_of(key: &str) -> &str {
    key.split("::").next().unwrap_or("")
}
/// `src/a.atto::process/1#x@0` -> `process/1`
pub fn fn_of(key: &str) -> String {
    let local = key.split("::").nth(1).unwrap_or(key);
    let end = local.find('#').unwrap_or(local.len());
    let local = &local[..end];
    let local = match local.rfind("/g") {
        Some(i) if local[i + 2..].chars().all(|c| c.is_ascii_digit()) && i + 2 < local.len() => {
            &local[..i]
        }
        _ => local,
    };
    format!("{}::{}", unit_of(key), local)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Function(String),
    Binding(String),
    Field(String),
    Location {
        unit: String,
        line: i64,
        col: Option<i64>,
    },
}

impl Target {
    pub fn json(&self) -> Value {
        match self {
            Target::Function(k) => json!({"kind":"function","key":k}),
            Target::Binding(k) => json!({"kind":"binding","key":k}),
            Target::Field(k) => json!({"kind":"field","key":k}),
            Target::Location { unit, line, col } => {
                json!({"kind":"location","unit":unit,"line":line,"col":col})
            }
        }
    }
}

const ENTRY_QNAMES: &[&str] = &["main"];

// Bound pending graph work separately from the requested output limit.
// Exhaustion is an error, not a complete answer with silently omitted edges.
const MAX_PENDING_GRAPH_ITEMS: usize = 4096;

fn reserve_graph_item(pending: usize) -> Result<()> {
    if pending >= MAX_PENDING_GRAPH_ITEMS {
        Err("index graph worklist budget exhausted".into())
    } else {
        Ok(())
    }
}


// Limit retained graph identity sets as well as pending work. Re-visiting
// an existing identity consumes no new slot, even at the exact boundary.
const MAX_RETAINED_GRAPH_ITEMS: usize = 4096;

fn insert_graph_item<T: Ord>(items: &mut BTreeSet<T>, value: T) -> Result<bool> {
    if items.contains(&value) {
        return Ok(false);
    }
    if items.len() >= MAX_RETAINED_GRAPH_ITEMS {
        return Err("index retained graph budget exhausted".into());
    }
    Ok(items.insert(value))
}

impl<'a> Index<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Index { conn }
    }

    pub fn all(&self, sql: &str, params: &[&dyn ToSql]) -> Result<Vec<Row>> {
        let mut st = self.conn.prepare_cached(sql).map_err(err)?;
        if st.column_count() > MAX_MATERIALIZED_COLUMNS {
            return Err("index column budget exhausted".into());
        }
        let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = st.query(params).map_err(err)?;
        let mut out = Vec::new();
        let mut used = 0;
        while let Some(r) = rows.next().map_err(err)? {
            if out.len() >= MAX_MATERIALIZED_ROWS {
                return Err("index row budget exhausted".into());
            }
            out.push(materialize_row(r, &names, &mut used)?);
        }
        Ok(out)
    }

    fn one(&self, sql: &str, params: &[&dyn ToSql]) -> Result<Option<Row>> {
        Ok(self.all(sql, params)?.into_iter().next())
    }

    pub fn snapshot(&self) -> Result<Value> {
        let g = self.one("SELECT value FROM meta WHERE key='generation'", &[])?;
        let units = self
            .one(
                "SELECT count(*) n, sum(outcome='rejected') rejected FROM units",
                &[],
            )?
            .unwrap_or_default();
        Ok(json!({
            "generation": g.as_ref().map(|r| sv(r, "value").to_string()),
            "units": iv(&units, "n"),
            "rejected_units": units.get("rejected").cloned().unwrap_or(json!(0)),
        }))
    }

    // ------------------------------------------------------------------
    // Resolution
    // ------------------------------------------------------------------

    fn unit_for_path(&self, p: &str) -> Result<Option<String>> {
        if let Some(r) = self.one("SELECT path FROM units WHERE path=?1", &[&p])? {
            return Ok(Some(sv(&r, "path").into()));
        }
        // Literal, case-sensitive component suffix. Never select an arbitrary
        // file when the same basename exists in several packages.
        let suffix = format!("/{p}");
        let rows = self.all(
            "SELECT path FROM units WHERE substr(path,-length(?1)) COLLATE BINARY = ?1 ORDER BY path LIMIT 2",
            &[&suffix],
        )?;
        if rows.len() > 1 {
            return Err(format!("ambiguous source path '{p}'; use the full indexed unit path"));
        }
        Ok(rows.first().map(|r| sv(r, "path").to_string()))
    }

    /// Resolve free-form input into index entities (best matches first).
    /// Accepts: a qualified key; `file.atto:LINE[:COL]`; `fn#binding`;
    /// a function qname (or `qname/arity`); a binding name; `Owner.field`.
    pub fn resolve(&self, input: &str) -> Result<Vec<Target>> {
        let input = input.trim();
        if input.contains("::") {
            if self
                .one("SELECT 1 FROM functions WHERE key=?1", &[&input])?
                .is_some()
            {
                return Ok(vec![Target::Function(input.into())]);
            }
            if self
                .one("SELECT 1 FROM bindings WHERE key=?1", &[&input])?
                .is_some()
            {
                return Ok(vec![Target::Binding(input.into())]);
            }
            if input.contains("::field:") {
                return Ok(vec![Target::Field(input.into())]);
            }
        }
        if let Some((path, rest)) = input.rsplit_once(".atto:") {
            let mut parts = rest.split(':');
            let line = parts.next().and_then(|s| s.parse::<i64>().ok())
                .filter(|n| *n > 0).ok_or("invalid source line")?;
            let col = parts.next().map(|s| {
                s.parse::<i64>().ok().filter(|n| *n > 0).ok_or("invalid source column")
            }).transpose()?;
            if parts.next().is_some() { return Err("invalid source location".into()); }
            let p = format!("{path}.atto");
            if let Some(unit) = self.unit_for_path(&p)? {
                return Ok(vec![Target::Location { unit, line, col }]);
            }
            return Err(format!("{p} is not indexed"));
        }
        if let Some((f, b)) = input.split_once('#') {
            let fq = f.split('/').next().unwrap_or(f);
            let rows = self.all("SELECT b.key FROM bindings b JOIN functions f ON f.key=b.fn WHERE (f.qname=?1 OR f.key LIKE ?2) AND b.name=?3 ORDER BY b.line",
                &[&fq, &format!("%::{f}"), &b])?;
            return Ok(rows
                .iter()
                .map(|r| Target::Binding(sv(r, "key").into()))
                .collect());
        }
        let mut out = Vec::new();
        let (q, arity) = match input.rsplit_once('/') {
            Some((q, a)) if a.chars().all(|c| c.is_ascii_digit()) && !a.is_empty() => {
                (q, Some(a.parse::<i64>().map_err(err)?))
            }
            _ => (input, None),
        };
        for r in self.all(
            "SELECT key, arity FROM functions WHERE qname=?1 ORDER BY key",
            &[&q],
        )? {
            if arity.is_none_or(|a| a == iv(&r, "arity")) {
                out.push(Target::Function(sv(&r, "key").into()));
            }
        }
        for r in self.all(
            "SELECT key FROM bindings WHERE name=?1 ORDER BY key",
            &[&input],
        )? {
            out.push(Target::Binding(sv(&r, "key").into()));
        }
        let fpat = format!("%::field:{input}");
        for r in self.all(
            "SELECT DISTINCT field FROM field_refs WHERE field LIKE ?1 ORDER BY field",
            &[&fpat],
        )? {
            out.push(Target::Field(sv(&r, "field").into()));
        }
        if out.is_empty() {
            let pat = format!("%{input}%");
            for r in self.all(
                "SELECT key FROM functions WHERE qname LIKE ?1 ORDER BY length(qname) LIMIT 10",
                &[&pat],
            )? {
                out.push(Target::Function(sv(&r, "key").into()));
            }
            for r in self.all(
                "SELECT key FROM bindings WHERE name LIKE ?1 ORDER BY length(name) LIMIT 10",
                &[&pat],
            )? {
                out.push(Target::Binding(sv(&r, "key").into()));
            }
        }
        Ok(out)
    }

    fn resolve_one(&self, input: &str) -> Result<(Target, Vec<Target>)> {
        let mut c = self.resolve(input)?;
        if c.is_empty() {
            return Err(format!("no indexed entity matches '{input}'"));
        }
        let first = c.remove(0);
        Ok((first, c))
    }

    /// Innermost function containing `unit:line`.
    pub fn function_at(&self, unit: &str, line: i64) -> Result<Option<String>> {
        let r = self.one("SELECT f.key FROM functions f JOIN units u ON u.id=f.unit_id WHERE u.path=?1 AND f.line<=?2 AND f.end_line>=?2 ORDER BY f.line DESC LIMIT 1",
            &[&unit, &line])?;
        if let Some(r) = r {
            return Ok(Some(sv(&r, "key").into()));
        }
        // Fall back to the nearest preceding function: a trailing `}` line or
        // a statement whose end the start-position AST cannot see.
        Ok(self.one("SELECT f.key FROM functions f JOIN units u ON u.id=f.unit_id WHERE u.path=?1 AND f.line<=?2 ORDER BY f.line DESC LIMIT 1",
            &[&unit, &line])?.map(|r| sv(&r, "key").to_string()))
    }

    /// Deepest guard governing `unit:line`.
    pub(crate) fn guard_at(&self, unit: &str, line: i64) -> Result<Option<String>> {
        let mut best: Option<(usize, String)> = None;
        for table in ["sites", "refs", "calls", "flows", "field_refs"] {
            let sql = format!("SELECT DISTINCT t.guard FROM {table} t JOIN units u ON u.id=t.unit_id WHERE u.path=?1 AND t.line=?2 AND t.guard IS NOT NULL");
            for r in self.all(&sql, &[&unit, &line])? {
                let g = sv(&r, "guard").to_string();
                let depth = self.guard_chain(&g)?.len();
                if best.as_ref().is_none_or(|(d, _)| depth > *d) {
                    best = Some((depth, g));
                }
            }
        }
        Ok(best.map(|b| b.1))
    }

    fn guard_row(&self, key: &str) -> Result<Option<Row>> {
        self.one("SELECT key, fn, parent, form, arm, line, col, text, reads, negates FROM guards WHERE key=?1", &[&key])
    }

    /// Guards from outermost to innermost.
    pub(crate) fn guard_chain(&self, key: &str) -> Result<Vec<Row>> {
        let mut chain = Vec::new();
        let mut cur = Some(key.to_string());
        let mut seen = BTreeSet::new();
        while let Some(k) = cur {
            if !seen.insert(k.clone()) {
                break;
            }
            let Some(r) = self.guard_row(&k)? else { break };
            cur = r.get("parent").and_then(Value::as_str).map(str::to_string);
            chain.push(r);
        }
        chain.reverse();
        Ok(chain)
    }

    /// Branch conditions that must hold to reach code under `guard`.
    pub fn conditions_for_guard(&self, guard: Option<&str>) -> Result<Vec<Value>> {
        let Some(g) = guard else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for r in self.guard_chain(g)? {
            let negates: Vec<String> = serde_json::from_str(sv(&r, "negates")).unwrap_or_default();
            for n in negates {
                if let Some(nr) = self.guard_row(&n)? {
                    out.push(json!({"condition": sv(&nr, "text"), "holds": false, "form": sv(&nr, "form"),
                        "line": iv(&nr, "line"), "guard": n}));
                }
            }
            let form = sv(&r, "form");
            if form != "else" {
                out.push(json!({"condition": sv(&r, "text"), "holds": true, "form": form,
                    "line": iv(&r, "line"), "guard": sv(&r, "key"),
                    "note": match form { "while" | "for" | "for-in" => "loop body: holds on each iteration that reaches here",
                        "match" => "inside a match on this subject (arm not modeled)", _ => "" }}));
            }
        }
        Ok(out)
    }

    fn function_row(&self, key: &str) -> Result<Option<Row>> {
        self.one("SELECT f.key, f.qname, f.arity, f.owner, f.ret, f.suspends, f.line, f.end_line, f.coverage, f.gaps, f.rejected, u.path unit
                  FROM functions f JOIN units u ON u.id=f.unit_id WHERE f.key=?1", &[&key])
    }

    fn fn_label(&self, key: &str) -> Result<String> {
        Ok(self
            .function_row(key)?
            .map(|r| sv(&r, "qname").to_string())
            .unwrap_or_else(|| key.to_string()))
    }

    /// Short description of any graph node.
    pub fn node(&self, key: &str) -> Result<Value> {
        if let Some(b) = self.one("SELECT b.key, b.name, b.type, b.role, b.mutable, b.line, f.qname fn FROM bindings b LEFT JOIN functions f ON f.key=b.fn WHERE b.key=?1", &[&key])? {
            return Ok(json!({"kind":"binding","key":key,"name":sv(&b,"name"),"type":sv(&b,"type"),"role":sv(&b,"role"),
                "mutable": iv(&b,"mutable")==1,"fn":sv(&b,"fn"),"unit":unit_of(key),"line":iv(&b,"line")}));
        }
        if let Some(f) = key.strip_suffix("#return") {
            return Ok(
                json!({"kind":"return","key":key,"fn":self.fn_label(f)?,"unit":unit_of(key)}),
            );
        }
        if let Some((f, i)) = key.rsplit_once("#param") {
            return Ok(
                json!({"kind":"param-port","key":key,"fn":self.fn_label(f)?,"index":i.parse::<i64>().ok()}),
            );
        }
        if let Some(b) = key.strip_prefix("builtin:") {
            return Ok(json!({"kind":"builtin","key":key,"name":b.split('#').next().unwrap_or(b)}));
        }
        if let Some(i) = key.find("::field:") {
            return Ok(json!({"kind":"field","key":key,"name":&key[i + 8..],"unit":unit_of(key)}));
        }
        Ok(json!({"kind":"unknown","key":key}))
    }

    fn source_lines(&self, unit: &str, from: i64, to: i64) -> Result<Vec<Value>> {
        let Some(r) = self.one("SELECT source FROM units WHERE path=?1", &[&unit])? else {
            return Ok(Vec::new());
        };
        let src = sv(&r, "source");
        Ok(src
            .lines()
            .enumerate()
            .filter(|(i, _)| (*i as i64 + 1) >= from && (*i as i64 + 1) <= to)
            .map(|(i, l)| json!({"line": i + 1, "text": l}))
            .collect())
    }

    pub(crate) fn line_text(&self, unit: &str, line: i64) -> Result<String> {
        Ok(self
            .source_lines(unit, line, line)?
            .first()
            .and_then(|v| v.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string())
    }

    // ------------------------------------------------------------------
    // Tools
    // ------------------------------------------------------------------

    pub fn resolve_tool(&self, input: &str, limit: usize) -> Result<Value> {
        let all = self.resolve(input)?;
        let total = all.len();
        let mut items = Vec::new();
        for t in all.iter().take(limit) {
            items.push(match t {
                Target::Function(k) => {
                    let f = self.function_row(k)?.unwrap_or_default();
                    json!({"kind":"function","key":k,"qname":sv(&f,"qname"),"arity":iv(&f,"arity"),"unit":sv(&f,"unit"),
                        "line":iv(&f,"line"),"coverage":sv(&f,"coverage")})
                }
                Target::Binding(k) | Target::Field(k) => self.node(k)?,
                Target::Location { unit, line, col } => {
                    let f = self.function_at(unit, *line)?;
                    let g = self.guard_at(unit, *line)?;
                    let refs = self.all("SELECT DISTINCT r.binding, r.access FROM refs r JOIN units u ON u.id=r.unit_id WHERE u.path=?1 AND r.line=?2", &[unit, line])?;
                    json!({"kind":"location","unit":unit,"line":line,"col":col,"text":self.line_text(unit,*line)?,
                        "function": f, "conditions": self.conditions_for_guard(g.as_deref())?,
                        "bindings": refs.iter().map(|r| json!({"key":sv(r,"binding"),"access":sv(r,"access")})).collect::<Vec<_>>()})
                }
            });
        }
        Ok(
            json!({"query": input, "matches": items, "total": total, "truncated": total > limit, "snapshot": self.snapshot()?}),
        )
    }

    pub fn describe(&self, input: &str) -> Result<Value> {
        let (t, others) = self.resolve_one(input)?;
        let fkey = match &t {
            Target::Function(k) => k.clone(),
            Target::Location { unit, line, .. } => self
                .function_at(unit, *line)?
                .ok_or("no function at that location")?,
            Target::Binding(k) | Target::Field(k) => {
                let mut v = self.node(k)?;
                let refs = self.all(
                    "SELECT access, count(*) n FROM refs WHERE binding=?1 GROUP BY access",
                    &[k],
                )?;
                let up = self.all(
                    "SELECT src, rel, line FROM flows WHERE dst=?1 ORDER BY line",
                    &[k],
                )?;
                let down = self.all(
                    "SELECT dst, rel, line FROM flows WHERE src=?1 ORDER BY line",
                    &[k],
                )?;
                v["references"] = Value::Array(refs.into_iter().map(Value::Object).collect());
                v["flows_in"] = Value::Array(up.into_iter().map(Value::Object).collect());
                v["flows_out"] = Value::Array(down.into_iter().map(Value::Object).collect());
                v["other_matches"] =
                    json!(others.iter().take(10).map(Target::json).collect::<Vec<_>>());
                v["snapshot"] = self.snapshot()?;
                return Ok(v);
            }
        };
        let f = self
            .function_row(&fkey)?
            .ok_or_else(|| format!("function {fkey} vanished"))?;
        let params = self.all("SELECT key, name, type, mutable, role FROM bindings WHERE fn=?1 AND param_index IS NOT NULL ORDER BY param_index", &[&fkey])?;
        let locals = self.all("SELECT name, type, mutable, line FROM bindings WHERE fn=?1 AND param_index IS NULL ORDER BY line", &[&fkey])?;
        let callers = self.all("SELECT c.fn caller, f.qname, c.line, c.call_kind FROM calls c LEFT JOIN functions f ON f.key=c.fn WHERE c.callee=?1 ORDER BY c.fn, c.line", &[&fkey])?;
        let callees = self.all(
            "SELECT DISTINCT callee, call_kind, certainty FROM calls WHERE fn=?1 ORDER BY callee",
            &[&fkey],
        )?;
        let guards = self.all(
            "SELECT form, line, text FROM guards WHERE fn=?1 ORDER BY line",
            &[&fkey],
        )?;
        let unit = sv(&f, "unit").to_string();
        Ok(json!({
            "kind":"function","key":fkey,"qname":sv(&f,"qname"),"arity":iv(&f,"arity"),"owner":sv(&f,"owner"),
            "returns":sv(&f,"ret"),"suspends":iv(&f,"suspends")==1,"unit":unit,"lines":[iv(&f,"line"),iv(&f,"end_line")],
            "coverage":sv(&f,"coverage"),"gaps":serde_json::from_str::<Value>(sv(&f,"gaps")).unwrap_or(Value::Null),
            "rejected": f.get("rejected").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()),
            "params": params, "locals": locals, "callers": callers, "callees": callees, "branches": guards,
            "source": self.source_lines(&unit, iv(&f,"line"), iv(&f,"end_line") + 1)?,
            "other_matches": others.iter().take(10).map(Target::json).collect::<Vec<_>>(),
            "snapshot": self.snapshot()?,
        }))
    }

    pub fn references(&self, input: &str, limit: usize) -> Result<Value> {
        // The exact count, page, enrichment and generation must describe
        // one committed snapshot, including for direct CLI/library callers.
        // MCP already owns a read transaction; do not nest it.
        if self.conn.is_autocommit() {
            let tx = self.conn.unchecked_transaction().map_err(err)?;
            let answer = self.references_snapshot(input, limit)?;
            tx.commit().map_err(err)?;
            Ok(answer)
        } else {
            self.references_snapshot(input, limit)
        }
    }

    fn references_snapshot(&self, input: &str, limit: usize) -> Result<Value> {
        let (t, others) = self.resolve_one(input)?;
        let sql_limit = i64::try_from(limit).unwrap_or(i64::MAX);
        // Count the same joined multiset as the page; never DISTINCT away
        // duplicate semantic facts. rowid only breaks ties within this
        // snapshot and is not an exported semantic identity or cursor.
        let (count_sql, page_sql, key) = match &t {
            Target::Binding(k) => (
                "SELECT count(*) FROM refs r JOIN units u ON u.id=r.unit_id WHERE r.binding=?1",
                "SELECT r.access, r.line, r.col, r.guard, u.path unit FROM refs r JOIN units u ON u.id=r.unit_id WHERE r.binding=?1 ORDER BY r.line, r.col, r.rowid LIMIT ?2",
                k,
            ),
            Target::Field(k) => (
                "SELECT count(*) FROM field_refs r JOIN units u ON u.id=r.unit_id WHERE r.field=?1",
                "SELECT r.access, r.line, r.col, r.guard, r.fn, u.path unit FROM field_refs r JOIN units u ON u.id=r.unit_id WHERE r.field=?1 ORDER BY u.path, r.line, r.rowid LIMIT ?2",
                k,
            ),
            Target::Function(k) => (
                "SELECT count(*) FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee=?1",
                "SELECT 'call' access, c.line, c.col, c.guard, c.fn, c.call_kind, u.path unit FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee=?1 ORDER BY u.path, c.line, c.rowid LIMIT ?2",
                k,
            ),
            Target::Location { .. } => return Err("references needs a binding, field or function, not a location".into()),
        };
        let total: i64 = self.conn.query_row(count_sql, [key], |r| r.get(0)).map_err(err)?;
        let rows = self.all(page_sql, &[key, &sql_limit])?;
        let mut items = Vec::new();
        for mut r in rows {
            let g = r.get("guard").and_then(Value::as_str).map(str::to_string);
            let unit = sv(&r, "unit").to_string();
            r.insert("text".into(), json!(self.line_text(&unit, iv(&r, "line"))?));
            r.insert(
                "conditions".into(),
                json!(self.conditions_for_guard(g.as_deref())?),
            );
            r.remove("guard");
            items.push(Value::Object(r));
        }
        let returned = i64::try_from(items.len()).map_err(err)?;
        Ok(
            json!({"target": t.json(), "references": items, "total": total, "truncated": total > returned,
            "other_matches": others.iter().take(10).map(Target::json).collect::<Vec<_>>(), "snapshot": self.snapshot()?}),
        )
    }

    fn fn_target(&self, input: &str) -> Result<(String, Vec<Target>)> {
        let (t, others) = self.resolve_one(input)?;
        let k = match t {
            Target::Function(k) => k,
            Target::Location { unit, line, .. } => self
                .function_at(&unit, line)?
                .ok_or("no function at that location")?,
            Target::Binding(k) | Target::Field(k) => self
                .all("SELECT fn FROM bindings WHERE key=?1", &[&k])?
                .first()
                .map(|r| sv(r, "fn").to_string())
                .ok_or_else(|| format!("'{input}' is not inside a function"))?,
        };
        Ok((k, others))
    }

    /// Callers (`reverse = true`) or callees, breadth-first up to `depth`.
    pub fn call_tree(
        &self,
        input: &str,
        reverse: bool,
        depth: usize,
        limit: usize,
    ) -> Result<Value> {
        let (root, others) = self.fn_target(input)?;
        let mut seen = BTreeSet::from([root.clone()]);
        let mut frontier = vec![root.clone()];
        let mut edges = Vec::new();
        let mut truncated = false;
        for d in 1..=depth {
            let mut next = Vec::new();
            for f in &frontier {
                let rows = if reverse {
                    self.all("SELECT c.fn other, c.line, c.col, c.call_kind, c.certainty, c.guard, u.path unit FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee=?1 ORDER BY c.fn, c.line", &[f])?
                } else {
                    self.all("SELECT c.callee other, c.line, c.col, c.call_kind, c.certainty, c.guard, u.path unit FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.fn=?1 ORDER BY c.line", &[f])?
                };
                for r in rows {
                    if edges.len() >= limit {
                        truncated = true;
                        break;
                    }
                    let other = sv(&r, "other").to_string();
                    let g = r.get("guard").and_then(Value::as_str).map(str::to_string);
                    let (from, to) = if reverse {
                        (other.clone(), f.clone())
                    } else {
                        (f.clone(), other.clone())
                    };
                    edges.push(json!({"depth": d, "from": self.fn_label(&from)?, "to": self.fn_label(&to)?,
                        "from_key": from, "to_key": to, "call_kind": sv(&r, "call_kind"), "certainty": sv(&r, "certainty"),
                        "unit": sv(&r, "unit"), "line": iv(&r, "line"),
                        "conditions": self.conditions_for_guard(g.as_deref())?}));
                    if insert_graph_item(&mut seen, other.clone())? && !other.starts_with("builtin:") {
                        next.push(other);
                    }
                }
            }
            frontier = next;
            if frontier.is_empty() {
                break;
            }
        }
        let mut partial = Vec::new();
        for k in &seen {
            if let Some(r) = self.function_row(k)? {
                if sv(&r, "coverage") != "full" {
                    partial.push(json!({"fn": sv(&r, "qname"), "gaps": serde_json::from_str::<Value>(sv(&r, "gaps")).unwrap_or(Value::Null)}));
                }
            }
        }
        Ok(
            json!({"root": self.fn_label(&root)?, "root_key": root, "direction": if reverse {"callers"} else {"callees"},
            "edges": edges, "truncated": truncated, "partial_coverage": partial,
            "note": if reverse { "callers are structural candidates; accepted units can still have partial functions and unmodeled calls" } else { "" },
            "other_matches": others.iter().take(10).map(Target::json).collect::<Vec<_>>(), "snapshot": self.snapshot()?}),
        )
    }

    /// Reverse execution paths from entry points to a location or function.
    pub fn paths(
        &self,
        to: &str,
        from: Option<&str>,
        avoid: &[String],
        max_paths: usize,
        max_depth: usize,
    ) -> Result<Value> {
        let (t, _) = self.resolve_one(to)?;
        let (target_fn, target_conditions, target_desc) = match &t {
            Target::Location { unit, line, .. } => {
                let f = self
                    .function_at(unit, *line)?
                    .ok_or("no function at that location")?;
                let g = self.guard_at(unit, *line)?;
                (
                    f,
                    self.conditions_for_guard(g.as_deref())?,
                    json!({"unit":unit,"line":line,"text":self.line_text(unit,*line)?}),
                )
            }
            _ => {
                let (f, _) = self.fn_target(to)?;
                (
                    f.clone(),
                    Vec::new(),
                    json!({"function": self.fn_label(&f)?}),
                )
            }
        };
        let from_keys: Option<BTreeSet<String>> = match from {
            Some(f) => Some(
                self.resolve(f)?
                    .into_iter()
                    .filter_map(|t| match t {
                        Target::Function(k) => Some(k),
                        _ => None,
                    })
                    .collect(),
            ),
            None => None,
        };
        let avoid_q: BTreeSet<&str> = avoid.iter().map(String::as_str).collect();
        // BFS over partial reverse paths: shortest paths first.
        #[derive(Clone)]
        struct Hop {
            caller: String,
            callee: String,
            line: i64,
            kind: String,
            certainty: String,
            guard: Option<String>,
            unit: String,
        }
        let mut queue: VecDeque<(String, Vec<Hop>)> =
            VecDeque::from([(target_fn.clone(), Vec::new())]);
        let mut found: Vec<(String, Vec<Hop>, &'static str)> = Vec::new();
        let mut expansions = 0usize;
        let mut truncated = false;
        while let Some((f, hops)) = queue.pop_front() {
            if found.len() >= max_paths {
                truncated = true;
                break;
            }
            expansions += 1;
            if expansions > 20_000 {
                truncated = true;
                break;
            }
            let callers = self.all("SELECT c.fn, c.line, c.call_kind, c.certainty, c.guard, u.path unit, f.qname FROM calls c JOIN units u ON u.id=c.unit_id LEFT JOIN functions f ON f.key=c.fn WHERE c.callee=?1 ORDER BY c.fn, c.line", &[&f])?;
            let qname = self.fn_label(&f)?;
            let is_from = from_keys.as_ref().is_some_and(|s| s.contains(&f));
            let entry = if is_from {
                Some("requested-entry")
            } else if from_keys.is_none() && ENTRY_QNAMES.contains(&qname.as_str()) {
                Some("main")
            } else if from_keys.is_none() && callers.is_empty() {
                Some("no-known-callers")
            } else {
                None
            };
            if let Some(kind) = entry {
                found.push((f.clone(), hops.clone(), kind));
                if is_from || kind == "main" {
                    continue;
                }
            }
            if hops.len() >= max_depth {
                truncated = true;
                continue;
            }
            for c in callers {
                let caller = sv(&c, "fn").to_string();
                if avoid_q.contains(sv(&c, "qname")) {
                    continue;
                }
                if caller == target_fn || hops.iter().any(|h| h.caller == caller) {
                    continue;
                } // no cycles
                let mut h = hops.clone();
                h.push(Hop {
                    caller: caller.clone(),
                    callee: f.clone(),
                    line: iv(&c, "line"),
                    kind: sv(&c, "call_kind").into(),
                    certainty: sv(&c, "certainty").into(),
                    guard: c.get("guard").and_then(Value::as_str).map(str::to_string),
                    unit: sv(&c, "unit").into(),
                });
                reserve_graph_item(queue.len())?;
                queue.push_back((caller, h));
            }
        }
        let mut paths = Vec::new();
        for (entry, hops, kind) in found {
            let mut seq = vec![self.fn_label(&entry)?];
            let mut steps = Vec::new();
            let mut conds = Vec::new();
            let mut fns = BTreeSet::from([entry.clone(), target_fn.clone()]);
            for h in hops.iter().rev() {
                let c = self.conditions_for_guard(h.guard.as_deref())?;
                conds.extend(c.iter().cloned().map(|mut v| {
                    v["at"] = json!(format!("{}:{}", h.unit, h.line));
                    v
                }));
                steps.push(json!({"from": self.fn_label(&h.caller)?, "to": self.fn_label(&h.callee)?, "call_kind": h.kind,
                    "certainty": h.certainty, "at": format!("{}:{}", h.unit, h.line), "conditions": c}));
                seq.push(self.fn_label(&h.callee)?);
                fns.insert(h.caller.clone());
            }
            conds.extend(target_conditions.iter().cloned());
            let mut polarity: BTreeMap<String, BTreeSet<bool>> = BTreeMap::new();
            for c in &conds {
                polarity
                    .entry(c["condition"].as_str().unwrap_or("").to_string())
                    .or_default()
                    .insert(c["holds"].as_bool().unwrap_or(true));
            }
            let contradictory: Vec<&String> = polarity
                .iter()
                .filter(|(_, p)| p.len() > 1)
                .map(|(c, _)| c)
                .collect();
            let mut partial = Vec::new();
            for k in &fns {
                if let Some(r) = self.function_row(k)? {
                    if sv(&r, "coverage") != "full" {
                        partial.push(sv(&r, "qname").to_string());
                    }
                }
            }
            paths.push(json!({
                "entry": self.fn_label(&entry)?, "entry_kind": kind, "sequence": seq, "steps": steps,
                "conditions": conds,
                "feasibility": "structural",
                "opposite_text_hints": contradictory,
                "partial_coverage": partial,
            }));
        }
        Ok(
            json!({"target": target_desc, "target_function": self.fn_label(&target_fn)?, "target_conditions": target_conditions,
            "paths_returned": paths.len(), "paths": paths, "truncated": truncated,
            "status": if truncated { "truncated" } else { "bounded-structural-search-complete" },
            "feasibility_legend": {"structural": "exists in the indexed call graph and branch structure; values not checked",
                "opposite_text_hints": "same spelling with opposite polarity, not an infeasibility proof"},
            "snapshot": self.snapshot()?}),
        )
    }

    pub fn conditions(&self, at: &str) -> Result<Value> {
        let (t, _) = self.resolve_one(at)?;
        let Target::Location { unit, line, .. } = &t else {
            return Err("conditions needs a file.atto:LINE location".into());
        };
        let g = self.guard_at(unit, *line)?;
        let f = self.function_at(unit, *line)?;
        Ok(
            json!({"at": format!("{unit}:{line}"), "text": self.line_text(unit, *line)?,
            "function": match &f { Some(k) => json!(self.fn_label(k)?), None => Value::Null },
            "conditions": self.conditions_for_guard(g.as_deref())?,
            "scope": "intraprocedural; use paths for caller-side conditions", "snapshot": self.snapshot()?}),
        )
    }

    /// Value lineage: `direction` = up (origins), down (descendants) or both.
    pub fn related(
        &self,
        input: &str,
        direction: &str,
        max_depth: usize,
        limit: usize,
    ) -> Result<Value> {
        let (t, others) = self.resolve_one(input)?;
        let seeds: Vec<String> = match &t {
            Target::Binding(k) | Target::Field(k) => vec![k.clone()],
            Target::Function(k) => vec![format!("{k}#return")],
            Target::Location { unit, line, .. } => self.all("SELECT DISTINCT r.binding FROM refs r JOIN units u ON u.id=r.unit_id WHERE u.path=?1 AND r.line=?2", &[unit, line])?
                .iter().map(|r| sv(r, "binding").to_string()).collect(),
        };
        let mut out = Vec::new();
        let mut truncated = false;
        for dir in match direction {
            "up" => vec!["up"],
            "down" => vec!["down"],
            _ => vec!["up", "down"],
        } {
            if seeds.len() > MAX_PENDING_GRAPH_ITEMS {
                return Err("index graph seed budget exhausted".into());
            }
            let mut seen: BTreeSet<String> = seeds.iter().cloned().collect();
            let mut queue: VecDeque<(String, usize, Vec<Value>)> =
                seeds.iter().map(|s| (s.clone(), 0, Vec::new())).collect();
            while let Some((n, d, path)) = queue.pop_front() {
                if d >= max_depth {
                    truncated = true;
                    continue;
                }
                let rows = if dir == "up" {
                    self.all("SELECT src other, rel, line, unit_id, (SELECT path FROM units WHERE id=flows.unit_id) unit FROM flows WHERE dst=?1 ORDER BY line", &[&n])?
                } else {
                    self.all("SELECT dst other, rel, line, unit_id, (SELECT path FROM units WHERE id=flows.unit_id) unit FROM flows WHERE src=?1 ORDER BY line", &[&n])?
                };
                for r in rows {
                    let other = sv(&r, "other").to_string();
                    if !insert_graph_item(&mut seen, other.clone())? {
                        continue;
                    }
                    let mut p = path.clone();
                    p.push(json!({"rel": sv(&r, "rel"), "from": if dir == "up" { &other } else { &n },
                        "to": if dir == "up" { &n } else { &other }, "at": format!("{}:{}", sv(&r, "unit"), iv(&r, "line"))}));
                    let rels: Vec<&str> = p.iter().filter_map(|h| h["rel"].as_str()).collect();
                    let kind = if rels.iter().all(|r| {
                        matches!(
                            *r,
                            "COPIED_FROM"
                                | "MOVED_FROM"
                                | "PASSED_AS"
                                | "BINDS_PARAM"
                                | "SENT_AS"
                                | "RETURNED_FROM"
                                | "BORROWED_FROM"
                        )
                    }) {
                        if rels.contains(&"RETURNED_FROM") {
                            "RETURN_FLOW"
                        } else {
                            "DIRECT_FLOW"
                        }
                    } else {
                        "DERIVED"
                    };
                    let node = self.node(&other)?;
                    let is_port = matches!(node["kind"].as_str(), Some("param-port"));
                    if !is_port {
                        if out.len() >= limit {
                            truncated = true;
                            break;
                        }
                        out.push(json!({"node": node, "direction": if dir == "up" {"origin"} else {"descendant"},
                            "distance": d + 1, "relation": kind, "first_edge": rels.first(),
                            "path": if p.len() <= 12 { Value::Array(p.clone()) } else { json!(format!("{} hops", p.len())) }}));
                    }
                    reserve_graph_item(queue.len())?;
                    queue.push_back((other, d + 1, p));
                }
            }
        }
        Ok(
            json!({"target": t.json(), "seeds": seeds, "direction": direction, "related": out, "truncated": truncated,
            "relation_legend": {"DIRECT_FLOW": "copy/move/borrow/argument/message flow; not proof of simultaneous equality",
                "RETURN_FLOW": "flow includes a return; not proof of value equality", "DERIVED": "derived relation; equality is unknown"},
            "other_matches": others.iter().take(10).map(Target::json).collect::<Vec<_>>(), "snapshot": self.snapshot()?}),
        )
    }

    /// Program slice from a location: backward (what influences it) or
    /// forward (what it influences). Data + control dependence.
    pub fn slice(&self, at: &str, backward: bool, max_depth: usize, limit: usize) -> Result<Value> {
        let (t, _) = self.resolve_one(at)?;
        let Target::Location { unit, line, .. } = &t else {
            return Err("slice needs a file.atto:LINE location".into());
        };
        let access = if backward { "read" } else { "write" };
        let mut seeds: BTreeSet<String> = self.all("SELECT DISTINCT r.binding FROM refs r JOIN units u ON u.id=r.unit_id WHERE u.path=?1 AND r.line=?2 AND r.access=?3", &[unit, line, &access])?
            .iter().map(|r| sv(r, "binding").to_string()).collect();
        for r in self.all("SELECT DISTINCT r.field FROM field_refs r JOIN units u ON u.id=r.unit_id WHERE u.path=?1 AND r.line=?2 AND r.access=?3", &[unit, line, &access])? {
            insert_graph_item(&mut seeds, sv(&r, "field").to_string())?;
        }
        let g = self.guard_at(unit, *line)?;
        let control = self.conditions_for_guard(g.as_deref())?;
        if backward {
            for c in &control {
                if let Some(gk) = c["guard"].as_str() {
                    if let Some(gr) = self.guard_row(gk)? {
                        let reads: Vec<String> =
                            serde_json::from_str(sv(&gr, "reads")).unwrap_or_default();
                        for read in reads {
                            insert_graph_item(&mut seeds, read)?;
                        }
                    }
                }
            }
        }
        if seeds.len() > MAX_PENDING_GRAPH_ITEMS {
            return Err("index graph seed budget exhausted".into());
        }
        let mut nodes: BTreeSet<String> = seeds.clone();
        let mut lines: BTreeSet<(String, i64)> = BTreeSet::from([(unit.clone(), *line)]);
        let mut queue: VecDeque<(String, usize)> = seeds.iter().map(|s| (s.clone(), 0)).collect();
        let mut truncated = false;
        while let Some((n, d)) = queue.pop_front() {
            if d >= max_depth {
                truncated = true;
                continue;
            }
            let rows = if backward {
                self.all("SELECT src other, line, (SELECT path FROM units WHERE id=flows.unit_id) unit FROM flows WHERE dst=?1", &[&n])?
            } else {
                self.all("SELECT dst other, line, (SELECT path FROM units WHERE id=flows.unit_id) unit FROM flows WHERE src=?1", &[&n])?
            };
            for r in rows {
                insert_graph_item(&mut lines, (sv(&r, "unit").to_string(), iv(&r, "line")))?;
                let o = sv(&r, "other").to_string();
                if insert_graph_item(&mut nodes, o.clone())? {
                    reserve_graph_item(queue.len())?;
                    queue.push_back((o, d + 1));
                }
            }
            if !backward {
                // Control dependence: statements under guards that read `n`.
                let pat = format!("%\"{}\"%", n.replace('"', ""));
                for gr in self.all("SELECT g.key FROM guards g WHERE g.reads LIKE ?1", &[&pat])? {
                    let gk = sv(&gr, "key").to_string();
                    for s in self.all("SELECT s.line, u.path unit FROM sites s JOIN units u ON u.id=s.unit_id WHERE s.guard=?1", &[&gk])? {
                        insert_graph_item(&mut lines, (sv(&s, "unit").to_string(), iv(&s, "line")))?;
                    }
                }
            }
            if lines.len() > limit {
                truncated = true;
                break;
            }
        }
        let mut stmts = Vec::new();
        for (u, l) in lines.iter().take(limit) {
            stmts.push(json!({"at": format!("{u}:{l}"), "text": self.line_text(u, *l)?}));
        }
        let mut described = Vec::new();
        for n in nodes.iter().take(limit) {
            let d = self.node(n)?;
            if d["kind"] != "param-port" {
                described.push(d);
            }
        }
        Ok(
            json!({"at": format!("{unit}:{line}"), "direction": if backward {"backward"} else {"forward"},
            "seeds": seeds, "control_conditions": control, "values": described, "statements": stmts,
            "truncated": truncated, "snapshot": self.snapshot()?}),
        )
    }

    fn classify_builtin(name: &str) -> &'static str {
        let n = name.trim_start_matches("builtin:");
        if n.starts_with("stdio.")
            || n.starts_with("process.stdout")
            || n.contains("stdout")
            || n.contains("stderr")
        {
            "io.write"
        } else if n == "sleeper" {
            "suspend.timer"
        } else if matches!(n, "And" | "Or" | "Xor" | "Some" | "Ok" | "Err" | "Error") {
            "pure"
        } else if n.contains('.') {
            "method"
        } else {
            "builtin"
        }
    }

    pub fn effects(&self, input: &str, depth: usize) -> Result<Value> {
        let (root, _) = self.fn_target(input)?;
        let mut seen = BTreeSet::from([root.clone()]);
        let mut queue = VecDeque::from([(root.clone(), vec![self.fn_label(&root)?])]);
        let mut direct = Vec::new();
        let mut transitive: BTreeMap<String, Value> = BTreeMap::new();
        let mut unknown = Vec::new();
        while let Some((f, via)) = queue.pop_front() {
            let fr = self.function_row(&f)?;
            let mut effs: Vec<(String, i64)> = Vec::new();
            if fr.as_ref().is_some_and(|r| iv(r, "suspends") == 1) {
                effs.push(("suspend".into(), iv(fr.as_ref().unwrap(), "line")));
            }
            if fr.as_ref().is_some_and(|r| sv(r, "coverage") != "full") {
                unknown.push(json!({"fn": self.fn_label(&f)?, "reason": "partial coverage"}));
            }
            for c in self.all(
                "SELECT callee, call_kind, certainty, line FROM calls WHERE fn=?1",
                &[&f],
            )? {
                let callee = sv(&c, "callee").to_string();
                match sv(&c, "call_kind") {
                    "builtin" => {
                        let e = Self::classify_builtin(&callee);
                        if e != "pure" && e != "method" {
                            effs.push((
                                format!("{e}:{}", callee.trim_start_matches("builtin:")),
                                iv(&c, "line"),
                            ));
                        }
                    }
                    "spawn" => effs.push((
                        format!(
                            "actor.spawn:{}",
                            callee.rsplit("actor:").next().unwrap_or("")
                        ),
                        iv(&c, "line"),
                    )),
                    "send" => {
                        effs.push((
                            format!("actor.send:{}", self.fn_label(&callee)?),
                            iv(&c, "line"),
                        ));
                        // Asynchronous causality: the receiver's effects happen in
                        // another actor, later. Follow it, but mark the hop.
                        if via.len() <= depth && insert_graph_item(&mut seen, callee.clone())? {
                            let mut v = via.clone();
                            v.push(format!("~> {} (async message)", self.fn_label(&callee)?));
                            reserve_graph_item(queue.len())?;
                            queue.push_back((callee, v));
                        }
                    }
                    _ => {
                        if sv(&c, "certainty") != "EXACT" {
                            unknown.push(
                                json!({"fn": self.fn_label(&f)?, "unresolved_callee": callee}),
                            );
                        }
                        if via.len() <= depth && insert_graph_item(&mut seen, callee.clone())? {
                            let mut v = via.clone();
                            v.push(self.fn_label(&callee)?);
                            reserve_graph_item(queue.len())?;
                            queue.push_back((callee, v));
                        }
                    }
                }
            }
            for (e, line) in effs {
                if f == root {
                    direct.push(json!({"effect": e, "line": line}));
                }
                transitive
                    .entry(e)
                    .or_insert_with(|| json!({"via": via.clone(), "line": line}));
            }
        }
        Ok(json!({"function": self.fn_label(&root)?, "direct": direct,
            "transitive": transitive.into_iter().map(|(e, v)| json!({"effect": e, "via": v["via"], "line": v["line"]})).collect::<Vec<_>>(),
            "unknown": unknown,
            "note": "effects come from resolved calls and builtins; transparent runtime parking is not an explicit effect",
            "snapshot": self.snapshot()?}))
    }

    pub fn actors(&self, name: Option<&str>) -> Result<Value> {
        let owners = self.all(
            "SELECT DISTINCT owner FROM functions WHERE owner LIKE 'actor:%' ORDER BY owner",
            &[],
        )?;
        let mut out = Vec::new();
        for o in owners {
            let actor = sv(&o, "owner").trim_start_matches("actor:").to_string();
            if name.is_some_and(|n| n != actor) {
                continue;
            }
            let fns = self.all(
                "SELECT key, qname, line FROM functions WHERE owner=?1 ORDER BY line",
                &[&sv(&o, "owner")],
            )?;
            let keys: Vec<String> = fns.iter().map(|r| sv(r, "key").to_string()).collect();
            let mut senders = Vec::new();
            for k in &keys {
                for c in self.all("SELECT c.fn, c.line, u.path unit, c.args FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee=?1 AND c.call_kind='send'", &[k])? {
                    senders.push(json!({"from": self.fn_label(sv(&c, "fn"))?, "at": format!("{}:{}", sv(&c, "unit"), iv(&c, "line")),
                        "payload_from": serde_json::from_str::<Value>(sv(&c, "args")).unwrap_or(Value::Null)}));
                }
            }
            let spat = format!("%::actor:{actor}");
            let mut spawners = Vec::new();
            for c in self.all("SELECT c.fn, c.line, u.path unit FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee LIKE ?1 AND c.call_kind='spawn'", &[&spat])? {
                spawners.push(json!({"from": self.fn_label(sv(&c, "fn"))?, "at": format!("{}:{}", sv(&c, "unit"), iv(&c, "line"))}));
            }
            let fpat = format!("%::field:{actor}.%");
            let fields = self.all("SELECT field, access, count(*) n FROM field_refs WHERE field LIKE ?1 GROUP BY field, access ORDER BY field", &[&fpat])?;
            let mut outgoing = Vec::new();
            for k in &keys {
                for c in self.all("SELECT callee, call_kind, line FROM calls WHERE fn=?1 AND call_kind IN ('send','spawn')", &[k])? {
                    outgoing.push(json!({"kind": sv(&c, "call_kind"), "to": self.fn_label(sv(&c, "callee"))?, "line": iv(&c, "line")}));
                }
            }
            out.push(json!({"actor": actor, "handlers": fns.iter().map(|r| json!({"fn": sv(r,"qname"), "line": iv(r,"line")})).collect::<Vec<_>>(),
                "spawned_by": spawners, "senders": senders, "sends_and_spawns": outgoing, "state_fields": fields}));
        }
        Ok(json!({"actors": out, "snapshot": self.snapshot()?,
            "note": "messages are modeled from resolved send/spawn sites; supervision and scheduling are not indexed yet"}))
    }

    pub fn impact(&self, input: &str, depth: usize, limit: usize) -> Result<Value> {
        let (t, _) = self.resolve_one(input)?;
        let callers = match &t {
            Target::Function(_) | Target::Location { .. } => {
                Some(self.call_tree(input, true, depth, limit)?)
            }
            _ => None,
        };
        let lineage = self.related(input, "down", depth.max(4), limit)?;
        let mut fns: BTreeSet<String> = BTreeSet::new();
        if let Some(c) = &callers {
            for e in c["edges"].as_array().into_iter().flatten() {
                fns.insert(e["from"].as_str().unwrap_or("").to_string());
            }
        }
        for r in lineage["related"].as_array().into_iter().flatten() {
            if let Some(f) = r["node"]["fn"].as_str() {
                fns.insert(f.to_string());
            }
        }
        fns.remove("");
        Ok(
            json!({"target": t.json(), "affected_functions": fns, "callers": callers.map(|c| c["edges"].clone()),
            "downstream_values": lineage["related"], "truncated": lineage["truncated"], "snapshot": self.snapshot()?}),
        )
    }

    pub fn status(&self) -> Result<Value> {
        let units = self.all("SELECT path, outcome, compiler, compiler_version, generation, diagnostic FROM units ORDER BY path", &[])?;
        let counts = self.one("SELECT (SELECT count(*) FROM functions) functions, (SELECT count(*) FROM functions WHERE coverage!='full') partial_functions,
            (SELECT count(*) FROM bindings) bindings, (SELECT count(*) FROM calls) calls, (SELECT count(*) FROM flows) flows,
            (SELECT count(*) FROM guards) guards, (SELECT count(*) FROM refs) refs", &[])?;
        let rejected: Vec<Value> = units.iter().filter(|u| sv(u, "outcome") == "rejected")
            .map(|u| json!({"unit": sv(u, "path"), "diagnostic": serde_json::from_str::<Value>(sv(u, "diagnostic")).unwrap_or(Value::Null)})).collect();
        Ok(
            json!({"snapshot": self.snapshot()?, "counts": counts, "rejected_units": rejected,
            "compilers": units.iter().map(|u| format!("{} {}", sv(u, "compiler"), sv(u, "compiler_version"))).collect::<BTreeSet<_>>()}),
        )
    }

    /// Read-only SQL escape hatch (recursive CTEs give Datalog-style rules).
    pub fn sql(&self, q: &str, limit: usize) -> Result<Value> {
        let head = q.trim_start().to_ascii_lowercase();
        if !(head.starts_with("select") || head.starts_with("with")) {
            return Err("only SELECT / WITH queries are allowed".into());
        }
        let mut st = self.conn.prepare(q).map_err(err)?;
        if !st.readonly() {
            return Err("statement is not read-only".into());
        }
        if st.column_count() > MAX_MATERIALIZED_COLUMNS {
            return Err("index column budget exhausted".into());
        }
        let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = st.query([]).map_err(err)?;
        let mut out = Vec::new();
        let mut truncated = false;
        let mut used = 0;
        while let Some(r) = rows.next().map_err(err)? {
            if out.len() >= limit {
                truncated = true;
                break;
            }
            if out.len() >= MAX_MATERIALIZED_ROWS {
                return Err("index row budget exhausted".into());
            }
            out.push(Value::Object(materialize_row(r, &names, &mut used)?));
        }
        Ok(json!({"columns": names, "rows": out, "truncated": truncated}))
    }

    /// Task-shaped context package within an approximate token budget.
    pub fn context(&self, target: &str, task: &str, max_tokens: usize) -> Result<Value> {
        let (t, _) = self.resolve_one(target)?;
        let mut sections: Vec<(&str, Value)> = Vec::new();
        let is_fn = matches!(t, Target::Function(_) | Target::Location { .. });
        sections.push(("target", self.describe(target)?));
        match task {
            "bug" | "investigate_bug" => {
                if matches!(t, Target::Location { .. }) {
                    sections.push(("conditions", self.conditions(target)?));
                    sections.push(("backward_slice", self.slice(target, true, 8, 60)?));
                }
                sections.push(("paths", self.paths(target, None, &[], 5, 12)?));
            }
            "refactor" | "impact" => {
                sections.push(("impact", self.impact(target, 4, 60)?));
                if !is_fn {
                    sections.push(("references", self.references(target, 60)?));
                }
            }
            "memory" | "ownership" | "investigate_memory_safety" => {
                sections.push(("lineage", self.related(target, "both", 8, 60)?));
                if is_fn {
                    sections.push(("effects", self.effects(target, 6)?));
                }
            }
            "perf" | "performance" => {
                if is_fn {
                    sections.push(("callees", self.call_tree(target, false, 4, 80)?));
                    sections.push(("effects", self.effects(target, 6)?));
                }
            }
            _ => {
                if is_fn {
                    sections.push(("callers", self.call_tree(target, true, 3, 40)?));
                }
                sections.push(("lineage", self.related(target, "both", 4, 30)?));
            }
        }
        // Budget: keep whole sections in priority order; shrink the last one.
        let mut out = Map::new();
        let mut used = 0usize;
        let mut dropped = Vec::new();
        for (name, mut v) in sections {
            strip_snapshot(&mut v);
            let cost = approximate_tokens(&v);
            if let Some(next) = admit_context_cost(used, cost, max_tokens) {
                used = next;
                out.insert(name.into(), v);
                continue;
            }
            let room = max_tokens.saturating_sub(used);
            if room > 200 {
                let s = shrink(v, room);
                if let Some(next) = admit_context_cost(used, approximate_tokens(&s), max_tokens) {
                    used = next;
                    out.insert(name.into(), s);
                    continue;
                }
            }
            dropped.push(name);
        }
        Ok(
            json!({"task": task, "target": t.json(), "approx_tokens": used, "max_tokens": max_tokens,
            "sections": out, "dropped_sections": dropped, "snapshot": self.snapshot()?}),
        )
    }
}

// Approximate section cost in serialized UTF-8 bytes, rounded upward.
// Not a tokenizer or a bound on JSON envelope/metadata allocation.
fn approximate_tokens(v: &Value) -> usize {
    v.to_string().len().div_ceil(4)
}

fn admit_context_cost(used: usize, cost: usize, cap: usize) -> Option<usize> {
    let remaining = cap.checked_sub(used)?;
    if cost <= remaining {
        used.checked_add(cost)
    } else {
        None
    }
}

fn strip_snapshot(v: &mut Value) {
    if let Some(m) = v.as_object_mut() {
        m.remove("snapshot");
        m.remove("other_matches");
    }
}

/// Truncate the longest arrays until the value fits `tokens` (≈ chars / 4).
pub fn shrink(mut v: Value, tokens: usize) -> Value {
    for _ in 0..64 {
        if approximate_tokens(&v) <= tokens {
            break;
        }
        if !halve_longest(&mut v) {
            break;
        }
    }
    v
}

fn halve_longest(v: &mut Value) -> bool {
    fn max_len(v: &Value) -> usize {
        match v {
            Value::Array(a) => a.len().max(a.iter().map(max_len).max().unwrap_or(0)),
            Value::Object(m) => m.values().map(max_len).max().unwrap_or(0),
            _ => 0,
        }
    }
    fn truncate_first(v: &mut Value, n: usize) -> bool {
        match v {
            Value::Array(a) if a.len() == n => {
                a.truncate(n / 2);
                // Preserve the truncation marker without keeping the same
                // number of entries for a two-element array.
                if n > 2 {
                    a.push(json!({"truncated":n-n/2}));
                } else {
                    a[0] = json!({"truncated":n});
                }
                true
            }
            Value::Array(a) => a.iter_mut().any(|x| truncate_first(x, n)),
            Value::Object(m) => m.values_mut().any(|x| truncate_first(x, n)),
            _ => false,
        }
    }
    let n = max_len(v);
    n > 1 && truncate_first(v, n)
}


#[cfg(test)]
mod pending_graph_budget_tests {
    use super::*;

    #[test]
    fn retained_identity_admission_is_failure_atomic_at_capacity() {
        let mut items = BTreeSet::new();
        for item in 0..MAX_RETAINED_GRAPH_ITEMS {
            assert!(insert_graph_item(&mut items, item).unwrap());
            assert!(!insert_graph_item(&mut items, item).unwrap());
        }
        let before = items.clone();
        assert!(insert_graph_item(&mut items, MAX_RETAINED_GRAPH_ITEMS).is_err());
        assert!(!insert_graph_item(&mut items, 0).unwrap());
        assert!(!insert_graph_item(&mut items, MAX_RETAINED_GRAPH_ITEMS - 1).unwrap());
        assert_eq!(items, before);
    }

    #[test]
    fn pending_work_admission_has_exact_boundary() {
        for pending in 0..=MAX_PENDING_GRAPH_ITEMS + 2 {
            assert_eq!(
                reserve_graph_item(pending).is_ok(),
                pending < MAX_PENDING_GRAPH_ITEMS
            );
        }
        assert!(reserve_graph_item(usize::MAX).is_err());
    }
}

#[cfg(test)]
mod context_budget_tests {
    use super::*;

    #[test]
    fn exact_fit_and_overflow_safe_admission() {
        for cap in 0..=32 {
            for used in 0..=34 {
                for cost in 0..=34 {
                    let actual = admit_context_cost(used, cost, cap);
                    let sum = used as u128 + cost as u128;
                    let expected = if sum <= cap as u128 { Some(sum as usize) } else { None };
                    assert_eq!(actual, expected);
                }
            }
        }
        assert_eq!(admit_context_cost(usize::MAX, 1, usize::MAX), None);
        assert_eq!(admit_context_cost(usize::MAX - 1, 1, usize::MAX), Some(usize::MAX));
    }

    #[test]
    fn nonshrinkable_section_does_not_fit() {
        let value = json!({"source":"é".repeat(2048)});
        let shrunk = shrink(value.clone(), 201);
        assert_eq!(shrunk, value);
        assert!(approximate_tokens(&shrunk) > 201);
        assert_eq!(admit_context_cost(0, approximate_tokens(&shrunk), 201), None);
        assert_eq!(approximate_tokens(&json!("é")), 1);
        assert_eq!(approximate_tokens(&json!("abc")), 2);
    }
}

#[cfg(test)]
mod materialization_tests {
    use super::*;

    #[test]
    fn charge_admission_matches_widened_reference() {
        for cap in 0..=32 {
            for used in 0..=34 {
                for cost in 0..=34 {
                    let sum = used as u128 + cost as u128;
                    assert_eq!(charge(used, cost, cap).ok(), (sum <= cap as u128).then_some(sum as usize));
                }
            }
        }
        assert!(charge(usize::MAX, 1, usize::MAX).is_err());
        assert_eq!(charge(usize::MAX - 1, 1, usize::MAX).unwrap(), usize::MAX);
    }

    #[test]
    fn materialization_preserves_normal_values_and_rejects_over_budget() {
        let conn = Connection::open_in_memory().unwrap();
        let index = Index::new(&conn);
        let rows = index.all("SELECT 'é' label, 7 n", &[]).unwrap();
        assert_eq!(rows[0]["label"], "é");
        assert_eq!(rows[0]["n"], 7);
        let oversized = "a".repeat(MAX_CELL_BYTES + 1);
        assert!(index.all("SELECT ?1 label", &[&oversized]).is_err());
        assert!(index.sql(&format!("SELECT printf('%0{}d', 1) label", MAX_CELL_BYTES + 1), 1).is_err());
        assert_eq!(index.all("SELECT 42 n", &[]).unwrap()[0]["n"], 42);
    }

    #[test]
    fn row_budget_is_enforced_without_returning_partial_typed_results() {
        let conn = Connection::open_in_memory().unwrap();
        let index = Index::new(&conn);
        let sql = "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<16385) SELECT x FROM n";
        assert!(index.all(sql, &[]).is_err());
        assert!(index.sql(sql, MAX_MATERIALIZED_ROWS + 1).is_err());
        let limited = index.sql(sql, 10).unwrap();
        assert_eq!(limited["rows"].as_array().unwrap().len(), 10);
        assert_eq!(limited["truncated"], true);
    }
}

#[cfg(test)]
mod request_materialization_tests {
    use super::*;

    #[test]
    fn request_budget_is_cumulative_and_sticky() {
        let conn = Connection::open_in_memory().unwrap();
        let index = Index::new(&conn);
        // SELECT 1 AS n charges 64 + 64 + 1 + 32 = 161.
        let result = materialization_scope(322, || {
            assert_eq!(index.all("SELECT 1 AS n", &[])?[0]["n"], 1);
            assert_eq!(index.all("SELECT 2 AS n", &[])?[0]["n"], 2);
            assert!(index.all("SELECT 3 AS n", &[]).is_err());
            assert!(index.all("SELECT 4 AS n", &[]).is_err());
            Ok(42)
        });
        assert!(result.is_err());
        assert_eq!(index.all("SELECT 5 AS n", &[]).unwrap()[0]["n"], 5);
    }

    #[test]
    fn scopes_reject_nesting_and_reset_after_unwind() {
        assert!(materialization_scope(10, || {
            assert!(materialization_scope(100, || Ok(())).is_err());
            scoped_charge(10)?;
            assert!(scoped_charge(1).is_err());
            Ok(())
        }).is_err());
        let panic = std::panic::catch_unwind(|| {
            let _: Result<()> = materialization_scope(10, || panic!("scope unwind control"));
        });
        assert!(panic.is_err());
        assert!(materialization_scope(1, || scoped_charge(1)).is_ok());
    }

    #[test]
    fn budget_scope_does_not_cross_threads() {
        materialization_scope(0, || {
            let result = std::thread::spawn(|| materialization_scope(1, || scoped_charge(1)))
                .join().unwrap();
            assert!(result.is_ok());
            assert!(scoped_charge(1).is_err());
            Ok(())
        }).unwrap_err();
    }
}

#[cfg(test)]
mod typed_collection_budget_tests {
    use super::*;

    #[test]
    fn typed_collection_checks_budget_before_decoding() {
        let conn = Connection::open_in_memory().unwrap();
        let mut stmt = conn.prepare("SELECT 1 AS n UNION ALL SELECT 2 AS n").unwrap();
        let mut decoded = 0;
        let result = materialization_scope(161, || {
            collect_bounded(&mut stmt, [], |row| {
                decoded += 1;
                row.get::<_, i64>(0)
            })
        });
        assert!(result.is_err());
        assert_eq!(decoded, 1);
        assert_eq!(collect_bounded(&mut stmt, [], |row| row.get::<_, i64>(0)).unwrap(), vec![1, 2]);
    }

    #[test]
    fn typed_collection_preserves_null_and_type_errors() {
        let conn = Connection::open_in_memory().unwrap();
        let mut stmt = conn.prepare("SELECT NULL AS n").unwrap();
        assert_eq!(collect_bounded(&mut stmt, [], |row| row.get::<_, Option<String>>(0)).unwrap(), vec![None]);
        assert!(collect_bounded(&mut stmt, [], |row| row.get::<_, i64>(0)).is_err());
    }
}
