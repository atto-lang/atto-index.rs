//! The questions SREs and coding agents ask about a codebase, and the queries
//! that answer them from the index. One catalog drives MCP, the CLI and AQL.
//!
//! Every answer states its basis (compiler facts or source tokens), its known
//! limits, and how much of the workspace it covers, so an empty result is
//! never mistaken for proof of absence.

use serde_json::{json, Map, Value};

use crate::query::Index;
use crate::signals::{attrs_object, match_template, EXTRACTOR, HOLE};
use crate::{err, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Answered,
    Partial,
    /// Needs data that is not in source code; the answer says where to look.
    NotInSource,
}

#[derive(Debug, Clone, Copy)]
enum How {
    /// Rows with `unit`, `function`, `line`, `is_test`; `target` filters them.
    Sql(&'static str),
    /// Sites of these kinds in the target and everything it calls.
    Reach(&'static str),
    Callers,
    Callees,
    Impact,
    Describe,
    Effects,
    References,
    Origin,
    HandlersOf,
    /// `target` is a runtime message.
    MatchLog,
    Elsewhere,
}

pub struct Question {
    pub id: &'static str,
    pub text: &'static str,
    /// `sre`, `llm` or `both`.
    pub audience: &'static str,
    pub status: Status,
    /// `source_tokens`, `compiler_facts` or `both`.
    pub basis: &'static str,
    pub limits: &'static str,
    how: How,
}

impl Question {
    pub fn needs_target(&self) -> bool {
        !matches!(self.how, How::Sql(_) | How::Elsewhere)
    }
    fn json(&self, rank: usize) -> Value {
        json!({"rank": rank, "id": self.id, "question": self.text, "audience": self.audience,
            "status": status(self.status), "basis": self.basis, "limits": self.limits,
            "target": match self.how {
                How::MatchLog => "required: the log message",
                _ if self.needs_target() => "required: function, NAME or FILE:LINE",
                How::Elsewhere => "none",
                _ => "optional: file, directory or function name",
            }})
    }
}

fn status(s: Status) -> &'static str {
    match s {
        Status::Answered => "answered",
        Status::Partial => "partial",
        Status::NotInSource => "not_in_source",
    }
}

const fn q(id: &'static str, text: &'static str, audience: &'static str, status: Status, basis: &'static str, limits: &'static str, how: How) -> Question {
    Question { id, text, audience, status, basis, limits, how }
}

use How::*;
use Status::*;

const SRC: &str = "source_tokens";
const COMPILER: &str = "compiler_facts";
const BOTH: &str = "both";

/// In rank order. See `docs/OPERATIONAL_QUESTIONS_V1.md` for how it was ranked.
pub const QUESTIONS: &[Question] = &[
    q("which-log", "Which line of code produced this log or error message?", "both", Answered, SRC,
        "Messages built in another function and passed in as a value have no text to match.", MatchLog),
    q("callers", "Who calls this, and under what conditions?", "both", Answered, COMPILER,
        "For files the compiler rejected, calls are matched by name and marked as such.", Callers),
    q("impact", "What could break if I change this?", "both", Answered, COMPILER,
        "Structural candidates. For files the compiler rejected, only callers matched by name.", Impact),
    q("errors-raised", "What errors can this raise, including from what it calls?", "both", Partial, BOTH,
        "Follows compiler-resolved calls four levels deep. Does not subtract errors that are caught on the way.", Reach("'raise','crash','error_value'")),
    q("swallowed-errors", "Where are errors caught and then ignored, or only logged?", "both", Answered, SRC,
        "`handles_silently` handlers may recover correctly; read them before calling them bugs.",
        Sql("SELECT unit, fn_name function, line, json_extract(attrs,'$.disposition') disposition, json_extract(attrs,'$.end_line') end_line, is_test FROM site WHERE kind='handler' AND json_extract(attrs,'$.disposition') IN ('empty','log_only','handles_silently') ORDER BY is_test, CASE json_extract(attrs,'$.disposition') WHEN 'empty' THEN 0 WHEN 'log_only' THEN 1 ELSE 2 END, unit, line")),
    q("definition", "Where is this defined and what is its shape?", "llm", Answered, COMPILER,
        "For files the compiler rejected, gives the location only.", Describe),
    q("dependencies", "What outside services, databases, queues and files does this use?", "both", Partial, SRC,
        "Recognises standard-library style calls such as http.get; a wrapper with another name is listed only where it makes the underlying call.",
        Sql("SELECT unit, fn_name function, line, name call, json_extract(attrs,'$.resource') resource, template target, is_test FROM site WHERE kind='io' ORDER BY is_test, resource, unit, line")),
    q("missing-timeouts", "Which network, database or queue calls have no visible timeout?", "sre", Partial, SRC,
        "Looks for a timeout or deadline call in the same function. A default set in the client or by a caller is not seen.",
        Sql("SELECT unit, fn_name function, line, name call, json_extract(attrs,'$.resource') resource, is_test FROM site s WHERE kind='io' AND json_extract(attrs,'$.resource')!='filesystem' AND NOT EXISTS(SELECT 1 FROM op_sites_v1 t WHERE t.unit_id=s.unit_id AND t.fn_name=s.fn_name AND t.kind='timeout') ORDER BY is_test, unit, line")),
    q("retries", "Where do we retry, and is each retry bounded with a wait between attempts?", "sre", Partial, SRC,
        "Finds retry-named calls and loops that count attempts. For a call, the bound and wait are inside the callee.",
        Sql("SELECT unit, fn_name function, line, name form, json_extract(attrs,'$.bounded') bounded, json_extract(attrs,'$.waits') waits, is_test FROM site WHERE kind='retry' ORDER BY is_test, bounded, waits, unit, line")),
    q("entry-points", "What are the entry points: programs, routes and listening ports?", "both", Partial, SRC,
        "Routes are found when the path is a literal starting with `/`.",
        Sql("SELECT unit, name function, line, 'program' kind, NULL detail, is_test FROM (SELECT f.*, u.path unit, c.is_test FROM op_functions_v1 f JOIN units u ON u.id=f.unit_id JOIN op_scans_v1 c ON c.unit_id=f.unit_id) WHERE name='main' UNION ALL SELECT unit, fn_name, line, kind, trim(coalesce(json_extract(attrs,'$.method'),'')||' '||coalesce(template,'')), is_test FROM site WHERE kind IN ('route','listen') ORDER BY is_test, kind, unit, line")),
    q("crash-sites", "What can crash the process?", "sre", Answered, SRC,
        "Lists unwrap, expect, panic, assert, unreachable and todo. Arithmetic, bounds and memory traps are not included.",
        Sql("SELECT unit, fn_name function, line, name form, template message, is_test FROM site WHERE kind='crash' ORDER BY is_test, unit, line")),
    q("callees", "What does this call, step by step?", "llm", Answered, COMPILER,
        "For files the compiler rejected, calls are matched by name.", Callees),
    q("effects", "What side effects does this have, directly or through its callees?", "both", Answered, COMPILER,
        "Unknown callees are reported as unknown. Needs a file the compiler accepts.", Effects),
    q("who-catches", "Who handles an error raised by this?", "both", Partial, BOTH,
        "Finds direct calls made inside a try block with a handler, not handlers further up the call chain.", HandlersOf),
    q("logs", "What does this code log, and at what level?", "both", Answered, SRC,
        "`stdio` output is included and may be ordinary program output. Level is null when the code does not state one.",
        Sql("SELECT unit, fn_name function, line, severity, template message, json_extract(attrs,'$.channel') channel, json_extract(attrs,'$.values') \"values\", is_test FROM site WHERE kind='log' ORDER BY is_test, unit, line")),
    q("logs-on-path", "Which log lines should I expect to see when this runs?", "both", Partial, BOTH,
        "Follows compiler-resolved calls four levels deep; which ones appear depends on the branches taken.", Reach("'log','span','metric'")),
    q("config", "What environment variables and settings does it read, and which have no default?", "both", Partial, SRC,
        "A default applied on a later line is not seen, so `has_default` 0 means none next to the read.",
        Sql("SELECT unit, fn_name function, line, template setting, json_extract(attrs,'$.has_default') has_default, name call, is_test FROM site WHERE kind='config' ORDER BY is_test, has_default, setting, unit, line")),
    q("unlogged-errors", "Which errors are raised by functions that log nothing?", "sre", Partial, SRC,
        "A caller may log the error. Use errors-raised and who-catches to follow one.",
        Sql("SELECT unit, fn_name function, line, name error, template message, is_test FROM site s WHERE kind='raise' AND json_extract(attrs,'$.rethrow')=0 AND NOT EXISTS(SELECT 1 FROM op_sites_v1 t WHERE t.unit_id=s.unit_id AND t.fn_name=s.fn_name AND t.kind='log') ORDER BY is_test, unit, line")),
    q("uninstrumented", "Which functions do outside work with no log, span or metric?", "sre", Partial, SRC,
        "Instrumentation added by a caller or a wrapper is not seen.",
        Sql("SELECT unit, fn_name function, min(line) line, count(*) operations, group_concat(DISTINCT name) calls, is_test FROM site s WHERE kind IN ('io','route','listen') AND NOT EXISTS(SELECT 1 FROM op_sites_v1 t WHERE t.unit_id=s.unit_id AND t.fn_name=s.fn_name AND t.kind IN ('log','span','metric')) GROUP BY unit, fn_name ORDER BY is_test, operations DESC, unit")),
    q("sensitive-logs", "Could any log line expose passwords, tokens or keys?", "both", Partial, SRC,
        "Judged by identifier name; a secret held in a neutrally named variable is missed.",
        Sql("SELECT unit, fn_name function, line, template message, json_extract(attrs,'$.sensitive') sensitive, is_test FROM site WHERE kind='log' AND json_array_length(attrs,'$.sensitive')>0 ORDER BY is_test, unit, line")),
    q("spans", "What trace spans exist, and are any never finished?", "sre", Partial, SRC,
        "`finished` 0 means no finish on that name in the same function; the span may be handed to another one.",
        Sql("SELECT unit, fn_name function, line, template span, json_extract(attrs,'$.finished') finished, is_test FROM site WHERE kind='span' ORDER BY is_test, finished, unit, line")),
    q("metrics", "What metrics are emitted, and which risk high cardinality?", "sre", Partial, SRC,
        "Cardinality is judged by label name, such as ids, emails and paths.",
        Sql("SELECT unit, fn_name function, line, template metric, json_extract(attrs,'$.instrument') instrument, json_extract(attrs,'$.high_cardinality') high_cardinality, is_test FROM site WHERE kind='metric' ORDER BY is_test, unit, line")),
    q("contextless-errors", "Which error messages carry no identifying values?", "sre", Answered, SRC,
        "Counts logs at ERROR or above, raised errors and crash messages.",
        Sql("SELECT unit, fn_name function, line, kind, template message, is_test FROM site WHERE (kind='log' AND severity>=17 OR kind IN ('raise','crash')) AND template IS NOT NULL AND template!='' AND instr(template,'<*>')=0 ORDER BY is_test, unit, line")),
    q("ambiguous-logs", "Which log messages cannot be traced to one line?", "both", Answered, SRC,
        "Lists text used in more than one place, and messages with no fixed text.",
        Sql("SELECT unit, fn_name function, line, template message, CASE WHEN json_extract(attrs,'$.searchable')=0 THEN 'no_fixed_text' ELSE 'repeated' END reason, is_test FROM site WHERE kind='log' AND (json_extract(attrs,'$.searchable')=0 OR template IN (SELECT template FROM op_sites_v1 WHERE kind='log' GROUP BY template HAVING count(*)>1)) ORDER BY is_test, reason DESC, template, unit, line")),
    q("value-origin", "Where does this value come from?", "llm", Answered, COMPILER,
        "Follows recorded data flow; gaps in partial functions remain.", Origin),
    q("references", "Where is this read or modified?", "llm", Answered, COMPILER,
        "Uses in rejected files are missing.", References),
    q("noisy-logs", "Which log statements sit inside loops and could flood output?", "sre", Answered, SRC,
        "Does not know how often the loop runs or whether a level check disables it.",
        Sql("SELECT unit, fn_name function, line, template message, severity, is_test FROM site WHERE kind='log' AND json_extract(attrs,'$.in_loop')=1 ORDER BY is_test, unit, line")),
    q("locks", "Where are locks taken, and is slow work done in the same function?", "sre", Partial, SRC,
        "`outside_calls` counts I/O in the whole function, not only while the lock is held.",
        Sql("SELECT unit, fn_name function, line, name lock, (SELECT count(*) FROM op_sites_v1 t WHERE t.unit_id=s.unit_id AND t.fn_name=s.fn_name AND t.kind IN ('io','sleep')) outside_calls, is_test FROM site s WHERE kind='lock' ORDER BY is_test, outside_calls DESC, unit, line")),
    q("background-work", "What runs concurrently or in the background?", "both", Answered, SRC,
        "For actor message flow, use the actors query.",
        Sql("SELECT unit, fn_name function, line, name spawned, is_test FROM site WHERE kind='spawn' ORDER BY is_test, unit, line")),
    q("endless-loops", "Which loops run forever, and can they stop or yield?", "sre", Partial, SRC,
        "Finds `while true` style loops. A loop whose condition never changes is not recognised.",
        Sql("SELECT unit, fn_name function, line, json_extract(attrs,'$.exits') exits, json_extract(attrs,'$.yields') yields, is_test FROM site WHERE kind='forever_loop' ORDER BY is_test, exits, yields, unit, line")),
    q("unreleased-resources", "Which opened files or connections are not visibly closed?", "sre", Partial, SRC,
        "Looks for a close or a defer in the same function; ownership may release it automatically or pass it on.",
        Sql("SELECT unit, fn_name function, line, name call, json_extract(attrs,'$.binding') binding, is_test FROM site WHERE kind='io' AND json_extract(attrs,'$.acquires')=1 AND json_extract(attrs,'$.released')=0 ORDER BY is_test, unit, line")),
    q("fixed-waits", "Where does the code sleep, and is it polling?", "sre", Answered, SRC,
        "`in_loop` 1 suggests polling.",
        Sql("SELECT unit, fn_name function, line, name call, json_extract(attrs,'$.in_loop') in_loop, is_test FROM site WHERE kind='sleep' ORDER BY is_test, in_loop DESC, unit, line")),
    q("hard-coded-endpoints", "Which hosts and addresses are hard-coded?", "sre", Answered, SRC,
        "Only the scheme and host are stored. Includes documentation-style URLs in strings.",
        Sql("SELECT unit, fn_name function, line, template endpoint, json_extract(attrs,'$.userinfo') has_credentials, is_test FROM site WHERE kind='endpoint' ORDER BY is_test, has_credentials DESC, endpoint, unit, line")),
    q("hard-coded-secrets", "Are any credentials written into the source?", "both", Partial, SRC,
        "Judged by variable name. The value is never stored in this table or returned.",
        Sql("SELECT unit, fn_name function, line, name variable, json_extract(attrs,'$.length') length, is_test FROM site WHERE kind='secret_literal' ORDER BY is_test, unit, line")),
    q("dead-code", "Which functions does nothing call?", "llm", Partial, SRC,
        "Matched by name across the workspace. Skips constructors and on_ hooks. Callers outside the workspace, and functions passed as values, are not seen. Confirm before deleting.",
        Sql("SELECT u.path unit, f.name function, f.line, c.is_test FROM op_functions_v1 f JOIN units u ON u.id=f.unit_id JOIN op_scans_v1 c ON c.unit_id=f.unit_id WHERE f.last NOT IN ('main','receive','new','constructor','destructor') AND substr(f.last,1,3)!='on_' AND NOT EXISTS(SELECT 1 FROM op_calls_v1 k WHERE k.last=f.last AND NOT (k.unit_id=f.unit_id AND k.fn_name=f.name)) AND NOT EXISTS(SELECT 1 FROM calls k WHERE k.callee=f.fn AND k.fn!=f.fn) ORDER BY c.is_test, u.path, f.line")),
    q("untested", "Which functions are not called by any test file?", "llm", Partial, SRC,
        "Direct calls only, matched by name, from files under a test directory or named *_test.atto. Coverage maps give stronger evidence when present.",
        Sql("SELECT u.path unit, f.name function, f.line, 0 is_test FROM op_functions_v1 f JOIN units u ON u.id=f.unit_id JOIN op_scans_v1 c ON c.unit_id=f.unit_id WHERE c.is_test=0 AND f.last!='main' AND NOT EXISTS(SELECT 1 FROM op_calls_v1 k JOIN op_scans_v1 t ON t.unit_id=k.unit_id WHERE k.last=f.last AND t.is_test=1) ORDER BY u.path, f.line")),
    q("rationale", "Why was it written this way?", "llm", Partial, SRC,
        "Returns comments that give a reason or a rule. Reasons that live in commits or reviews are not here.",
        Sql("SELECT unit, fn_name function, line, template comment, is_test FROM site WHERE kind='rationale' ORDER BY is_test, unit, line")),
    q("unfinished-work", "What is marked unfinished or risky?", "both", Answered, SRC,
        "Finds TODO, FIXME, HACK and XXX comments.",
        Sql("SELECT unit, fn_name function, line, template comment, is_test FROM site WHERE kind='marker' ORDER BY is_test, unit, line")),
    q("recent-changes", "What changed recently near this line?", "both", NotInSource, "git_history",
        "Run `atto-index hist update`, then `atto-index hist suspects PATH:LINE`.", Elsewhere),
    q("live-health", "What is failing or slow right now, and who is on call?", "sre", NotInSource, "runtime_telemetry",
        "Needs logs, metrics, traces and an ownership list. Use which-log to go from a live message back to code, and `atto-index run` for programs on this machine.", Elsewhere),
];

/// Joined view every SQL question reads.
const SITE: &str = "WITH site AS (SELECT s.*, u.path unit, c.is_test FROM op_sites_v1 s JOIN units u ON u.id=s.unit_id JOIN op_scans_v1 c ON c.unit_id=s.unit_id)";

pub fn catalog(audience: Option<&str>) -> Result<Value> {
    if audience.is_some_and(|a| !matches!(a, "sre" | "llm")) {
        return Err("audience must be sre or llm".into());
    }
    let rows: Vec<Value> = QUESTIONS.iter().enumerate()
        .filter(|(_, x)| audience.is_none_or(|a| x.audience == "both" || x.audience == a))
        .map(|(i, x)| x.json(i + 1)).collect();
    let count = |s: Status| QUESTIONS.iter().filter(|x| x.status == s).count();
    Ok(json!({"questions": rows, "total": QUESTIONS.len(), "answered": count(Answered),
        "partial": count(Partial), "not_in_source": count(NotInSource)}))
}

/// How much of the workspace the layer covers.
fn coverage(ix: &Index<'_>) -> Result<Value> {
    let rows = ix.all("SELECT count(*) files, coalesce(sum(s.unit_id IS NOT NULL AND s.extractor=?1),0) scanned, coalesce(sum(u.outcome='rejected'),0) compiler_rejected, coalesce(sum(s.problem IS NOT NULL),0) scan_problems FROM units u LEFT JOIN op_scans_v1 s ON s.unit_id=u.id", &[&EXTRACTOR])?;
    Ok(rows.into_iter().next().map(Value::Object).unwrap_or(Value::Null))
}

fn complete(basis: &str, coverage: &Value) -> bool {
    let n = |k: &str| coverage[k].as_i64().unwrap_or(0);
    let source = n("scanned") == n("files") && n("scan_problems") == 0;
    let compiler = n("compiler_rejected") == 0;
    match basis {
        SRC => source,
        COMPILER => compiler,
        _ => source && compiler,
    }
}

/// Lists are stored as JSON text; hand them back as lists.
fn tidy(mut row: Map<String, Value>) -> Value {
    for key in ["values", "sensitive", "high_cardinality"] {
        if let Some(parsed) = row.get(key).and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()) {
            row.insert(key.into(), parsed);
        }
    }
    if row.get("function").and_then(Value::as_str) == Some("") {
        row.insert("function".into(), json!("(top level)"));
    }
    Value::Object(row)
}

pub fn answer(ix: &Index<'_>, question: &str, target: Option<&str>, limit: usize) -> Result<Value> {
    let limit = limit.clamp(1, 1000);
    let found = QUESTIONS.iter().enumerate()
        .find(|(i, x)| x.id == question || (i + 1).to_string() == question);
    let Some((i, x)) = found else {
        return Err(format!("unknown question {question:?}; list them with atto_index_questions"));
    };
    let target = target.map(str::trim).filter(|t| !t.is_empty());
    if x.needs_target() && target.is_none() {
        return Err(format!("question {} needs a target", x.id));
    }
    let t = target.unwrap_or("");
    let mut out = x.json(i + 1);
    let cover = coverage(ix)?;
    let result = match x.how {
        Sql(sql) => {
            let from = format!("{SITE} SELECT * FROM ({sql}) WHERE ?1 IS NULL OR unit=?1 OR substr(unit,1,length(rtrim(?1,'/'))+1)=rtrim(?1,'/')||'/' OR function=?1 OR function LIKE '%.'||?1");
            let total = ix.all(&format!("SELECT count(*) n FROM ({from})"), &[&target])?;
            let total = total.first().and_then(|r| r.get("n")).and_then(Value::as_i64).unwrap_or(0);
            if total == 0 && target.is_some() {
                // A mistyped target must not read as a clean result.
                let known = ix.all("SELECT 1 FROM units u WHERE u.path=?1 OR substr(u.path,1,length(rtrim(?1,'/'))+1)=rtrim(?1,'/')||'/' UNION ALL SELECT 1 FROM op_functions_v1 WHERE name=?1 OR name LIKE '%.'||?1 LIMIT 1", &[&target])?;
                if known.is_empty() {
                    return Err(format!("no indexed file, directory or function named {t:?}"));
                }
            }
            let bound = limit as i64;
            let rows: Vec<Value> = ix.all(&format!("{from} LIMIT ?2"), &[&target, &bound])?.into_iter().map(tidy).collect();
            json!({"total": total, "truncated": total > bound, "rows": rows})
        }
        Reach(kinds) => reach(ix, t, kinds, limit)?,
        HandlersOf => handlers_of(ix, t, limit)?,
        MatchLog => match_log(ix, t, limit)?,
        Callers => with_names(ix, t, limit, true, ix.call_tree(t, true, 3, limit))?,
        Callees => with_names(ix, t, limit, false, ix.call_tree(t, false, 3, limit))?,
        Impact => with_names(ix, t, limit, true, ix.impact(t, 4, limit))?,
        Describe => or_definitions(ix, t, ix.describe(t))?,
        Effects => or_definitions(ix, t, ix.effects(t, 8))?,
        References => or_definitions(ix, t, ix.references(t, limit))?,
        Origin => or_definitions(ix, t, ix.related(t, "up", 12, limit))?,
        Elsewhere => Value::Null,
    };
    let complete = complete(x.basis, &cover);
    out["target"] = json!(target);
    if let Some(total) = result.get("total").and_then(Value::as_i64) {
        // Zero rows over an incomplete scan is not evidence of absence.
        out["finding"] = json!(if total > 0 { "found" } else if complete { "none_found" } else { "unknown" });
    }
    out["complete_coverage"] = json!(complete);
    out["coverage"] = cover;
    out["result"] = result;
    out["snapshot"] = ix.snapshot()?;
    Ok(out)
}

/// Functions declared under this name, read from source tokens.
fn definitions(ix: &Index<'_>, target: &str) -> Result<Vec<Value>> {
    let rows = ix.all("SELECT u.path unit, f.name function, f.line, f.end_line, u.outcome compiler_outcome FROM op_functions_v1 f JOIN units u ON u.id=f.unit_id WHERE f.last=?1 AND (f.name=?2 OR f.last=?2) ORDER BY unit, f.line LIMIT 50", &[&last(target), &target])?;
    Ok(rows.into_iter().map(Value::Object).collect())
}

fn last(target: &str) -> &str {
    target.rsplit('.').next().unwrap_or(target)
}

/// The compiler could not resolve `target`: say where it is declared instead
/// of failing, but only if it is declared somewhere.
fn or_definitions(ix: &Index<'_>, target: &str, facts: Result<Value>) -> Result<Value> {
    let why = match facts {
        Ok(v) => return Ok(v),
        Err(why) => why,
    };
    let found = definitions(ix, target)?;
    if found.is_empty() {
        return Err(why);
    }
    Ok(json!({"scope": "declarations_only", "compiler_facts": why, "definitions": found}))
}

/// Compiler edges when there are any, plus calls matched by name in files the
/// compiler rejected (or in every file when it could not resolve the target).
fn with_names(ix: &Index<'_>, target: &str, limit: usize, callers: bool, facts: Result<Value>) -> Result<Value> {
    let bound = limit as i64;
    let resolved = facts.is_ok();
    let mut out = or_definitions(ix, target, facts)?;
    let (filter, order) = if callers {
        ("(c.last=?1 OR c.name=?2)", "unit, c.line")
    } else {
        ("c.fn_name IN (SELECT name FROM op_functions_v1 f WHERE f.unit_id=c.unit_id AND f.last=?1 AND (f.name=?2 OR f.last=?2))", "unit, c.line")
    };
    let rows = ix.all(&format!("SELECT u.path unit, c.fn_name function, c.line, c.name call FROM op_calls_v1 c JOIN units u ON u.id=c.unit_id WHERE {filter} AND (?3=0 OR u.outcome='rejected') ORDER BY {order} LIMIT ?4"),
        &[&last(target), &target, &(resolved as i64), &bound])?;
    if !resolved {
        out["scope"] = json!("matched_by_name");
    }
    out["calls_matched_by_name"] = rows.into_iter().map(tidy).collect();
    Ok(out)
}

const REACH_DEPTH: i64 = 4;

fn reach(ix: &Index<'_>, target: &str, kinds: &str, limit: usize) -> Result<Value> {
    let columns = "u.path unit, s.fn_name function, s.line, s.kind, s.name, s.severity, s.template message";
    let bound = limit as i64 + 1;
    let resolved = ix.fn_target(target).ok().map(|(key, _)| key);
    let (rows, scope) = match &resolved {
        Some(key) => {
            let sql = format!("WITH RECURSIVE r(fn,depth) AS (SELECT ?1,0 UNION SELECT c.callee,r.depth+1 FROM r JOIN calls c ON c.fn=r.fn WHERE r.depth<{REACH_DEPTH}), near AS (SELECT fn,min(depth) depth FROM r GROUP BY fn) SELECT {columns}, near.depth FROM near JOIN op_sites_v1 s ON s.fn=near.fn JOIN units u ON u.id=s.unit_id WHERE s.kind IN ({kinds}) ORDER BY near.depth, unit, s.line LIMIT ?2");
            (ix.all(&sql, &[key, &bound])?, "function_and_callees")
        }
        // No compiler facts for this name: its own body is all we can read.
        None => {
            // Follow a call by name only where exactly one function has it.
            let sql = format!("WITH RECURSIVE one AS MATERIALIZED (SELECT last, max(unit_id) unit_id, max(name) name FROM op_functions_v1 GROUP BY last HAVING count(*)=1), r(unit_id,name,depth) AS (SELECT unit_id,name,0 FROM op_functions_v1 WHERE last=?3 AND (name=?1 OR last=?1) UNION SELECT one.unit_id,one.name,r.depth+1 FROM r JOIN op_calls_v1 c ON c.unit_id=r.unit_id AND c.fn_name=r.name JOIN one ON one.last=c.last WHERE r.depth<{REACH_DEPTH}), near AS (SELECT unit_id,name,min(depth) depth FROM r GROUP BY 1,2) SELECT {columns}, near.depth FROM near JOIN op_sites_v1 s ON s.unit_id=near.unit_id AND s.fn_name=near.name JOIN units u ON u.id=s.unit_id WHERE s.kind IN ({kinds}) ORDER BY near.depth, unit, s.line LIMIT ?2");
            if definitions(ix, target)?.is_empty() {
                return Err(format!("no function named {target:?}"));
            }
            (ix.all(&sql, &[&target, &bound, &last(target)])?, "matched_by_name")
        }
    };
    let truncated = rows.len() > limit;
    let rows: Vec<Value> = rows.into_iter().take(limit).map(tidy).collect();
    Ok(json!({"total": rows.len(), "truncated": truncated, "scope": scope, "rows": rows}))
}

fn handlers_of(ix: &Index<'_>, target: &str, limit: usize) -> Result<Value> {
    let bound = limit as i64 + 1;
    let (source, key, scope) = match ix.fn_target(target) {
        Ok((key, _)) => ("SELECT unit_id, line FROM calls WHERE callee=?1", key, "compiler_calls"),
        Err(why) if definitions(ix, target)?.is_empty() => return Err(why),
        Err(_) => ("SELECT unit_id, line FROM op_calls_v1 WHERE last=?1", last(target).to_string(), "matched_by_name"),
    };
    let rows = ix.all(&format!("SELECT u.path unit, h.fn_name function, c.line call_line, h.line, json_extract(h.attrs,'$.disposition') disposition FROM ({source}) c JOIN op_sites_v1 h ON h.unit_id=c.unit_id AND h.kind='handler' JOIN units u ON u.id=c.unit_id WHERE c.line BETWEEN json_extract(h.attrs,'$.try_from') AND json_extract(h.attrs,'$.try_to') ORDER BY unit, c.line, h.line LIMIT ?2"), &[&key, &bound])?;
    let bare = ix.all(&format!("SELECT count(*) n FROM ({source}) c WHERE NOT EXISTS(SELECT 1 FROM op_sites_v1 h WHERE h.unit_id=c.unit_id AND h.kind='handler' AND c.line BETWEEN json_extract(h.attrs,'$.try_from') AND json_extract(h.attrs,'$.try_to'))"), &[&key])?;
    let truncated = rows.len() > limit;
    let rows: Vec<Value> = rows.into_iter().take(limit).map(tidy).collect();
    Ok(json!({"total": rows.len(), "truncated": truncated, "scope": scope, "rows": rows,
        "calls_outside_any_try": bare.first().and_then(|r| r.get("n")).cloned()}))
}

/// Source statements whose template explains `message`, best first.
pub fn match_log(ix: &Index<'_>, message: &str, limit: usize) -> Result<Value> {
    let message = message.trim();
    if message.is_empty() || message.len() > 16 * 1024 {
        return Err("message must be 1 to 16384 bytes".into());
    }
    let limit = limit.clamp(1, 100);
    let mut st = ix.conn.prepare_cached("SELECT s.template, u.path, s.fn_name, s.line, s.kind, s.severity, s.attrs, c.is_test FROM op_sites_v1 s JOIN units u ON u.id=s.unit_id JOIN op_scans_v1 c ON c.unit_id=s.unit_id WHERE s.kind IN ('log','raise','crash','error_value') AND s.template IS NOT NULL").map_err(err)?;
    let mut rows = st.query([]).map_err(err)?;
    let mut hits: Vec<(bool, usize, i64, String, i64, Value)> = Vec::new();
    let (mut total, mut without_text) = (0usize, 0usize);
    while let Some(r) = rows.next().map_err(err)? {
        let template: String = r.get(0).map_err(err)?;
        if template.replace(HOLE, "").trim().chars().count() < 3 {
            without_text += 1;
            continue;
        }
        let Some((fixed, whole)) = match_template(&template, message) else { continue };
        // Short text inside a longer line matches by accident.
        if !whole && fixed < 8 {
            continue;
        }
        total += 1;
        let (unit, line): (String, i64) = (r.get(1).map_err(err)?, r.get(3).map_err(err)?);
        let is_test: i64 = r.get(7).map_err(err)?;
        let attrs = attrs_object(&r.get::<_, String>(6).map_err(err)?);
        let hit = json!({"unit": unit, "function": r.get::<_, String>(2).map_err(err)?, "line": line,
            "kind": r.get::<_, String>(4).map_err(err)?, "severity": r.get::<_, Option<i64>>(5).map_err(err)?,
            "template": template, "match": if whole { "whole_message" } else { "part_of_line" },
            "fixed_characters": fixed, "values": attrs.get("values"), "is_test": is_test == 1});
        hits.push((!whole, usize::MAX - fixed, is_test, unit, line, hit));
        // Keep memory bounded on a very common message.
        if hits.len() > 4 * limit + 256 {
            hits.sort_by(|a, b| (a.0, a.1, a.2, &a.3, a.4).cmp(&(b.0, b.1, b.2, &b.3, b.4)));
            hits.truncate(limit);
        }
    }
    hits.sort_by(|a, b| (a.0, a.1, a.2, &a.3, a.4).cmp(&(b.0, b.1, b.2, &b.3, b.4)));
    let mut out = Vec::new();
    for (_, _, _, unit, line, mut hit) in hits.into_iter().take(limit) {
        if let Some(guard) = ix.guard_at(&unit, line)? {
            hit["conditions"] = json!(ix.conditions_for_guard(Some(&guard))?);
        }
        out.push(hit);
    }
    Ok(json!({"total": total, "truncated": total > out.len(), "rows": out,
        "statements_without_fixed_text": without_text}))
}
