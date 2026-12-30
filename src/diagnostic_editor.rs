//! Read-only editor projections. Compiler text and positions are untrusted.
use crate::{agent_diagnostics, err, Result};
use rusqlite::{params, Connection, OpenFlags};
use serde_json::{json, Value};

fn location(source: &str, item: &Value) -> Option<Value> {
    let line = item["position"]["line"].as_u64()?.checked_sub(1)? as usize;
    let column = item["position"]["col"].as_u64()?.checked_sub(1)? as usize;
    let mut rows = source.split('\n');
    let mut offset = 0;
    for _ in 0..line {
        offset += rows.next()?.len() + 1;
    }
    let raw = rows.next()?;
    let row = raw.strip_suffix('\r').unwrap_or(raw);
    if row.contains('\r')
        || source[..offset]
            .split_terminator('\n')
            .any(|s| s.strip_suffix('\r').unwrap_or(s).contains('\r'))
    {
        return None;
    }
    let byte = row.chars().take(column).map(char::len_utf8).sum::<usize>();
    let (left, right) = row.split_at(byte);
    let start = left.encode_utf16().count();
    let mut width = 0;
    let mut suggestion = Value::Null;
    if item["code"] == "W_REDUNDANT_VAL_MUT" {
        // Restrict previews to a simple declaration at the start of a line.
        let head = left.trim_start_matches([' ', '\t']);
        if head.starts_with("val")
            && head.len() > 3
            && head[3..].bytes().all(|b| matches!(b, b' ' | b'\t'))
            && right
                .strip_prefix("mut")
                .is_some_and(|s| s.starts_with([' ', '\t']))
        {
            width = 3;
            suggestion = json!({"title":"Remove redundant mut","expected_text":"mut","replacement":"","requires_recheck":true});
        }
    } else if item["code"] == "E_BANG_KEYWORD_WHITESPACE"
        && (left.is_empty() || left.ends_with([' ', '\t', '{', ';', '(']))
    {
        if let Some(word) = ["throw!", "raise!", "panic!"].iter().find(|w| {
            right
                .strip_prefix(**w)
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
        }) {
            width = word.len();
            suggestion = json!({"title":"Separate keyword and operand","expected_text":word,
                "replacement":format!("{word} "),"requires_recheck":true});
        }
    }
    Some(
        json!({"range":{"start":{"line":line,"character":start},"end":{"line":line,"character":start+width}},
        "byte_start":offset+byte,"byte_end":offset+byte+width,
        "precision":if width==0 {"reported_point"} else {"matched_text"}, "preview":suggestion}),
    )
}

/// Convert already validated byte ranges in one source pass, including
/// repeated endpoints. Avoid rescanning a 64 KiB unit for each related span.
fn project_spans(source: &str, items: &[Value]) -> Vec<Value> {
    let mut points = std::collections::BTreeMap::new();
    for d in items {
        for span in std::iter::once(&d["primary_span"])
            .chain(d["related"].as_array().unwrap().iter().map(|r| &r["span"]))
        {
            if !span.is_null() {
                for key in ["start_byte", "end_byte"] {
                    points.insert(span[key].as_u64().unwrap() as usize, Value::Null);
                }
            }
        }
    }
    let (mut line, mut col, mut cr) = (0usize, 0usize, false);
    let mut chars = source.char_indices().peekable();
    for (offset, point) in &mut points {
        while let Some((_, ch)) = chars.next_if(|(i, _)| *i < *offset) {
            match ch {
                '\n' if cr => {}
                '\n' | '\r' => {
                    line += 1;
                    col = 0;
                }
                _ => col += ch.len_utf16(),
            }
            cr = ch == '\r';
        }
        *point = json!({"line":line,"character":col});
    }
    let range = |span: &Value| {
        if span.is_null() {
            return Value::Null;
        }
        let start = span["start_byte"].as_u64().unwrap() as usize;
        let end = span["end_byte"].as_u64().unwrap() as usize;
        json!({"byte_start":start,"byte_end":end,"precision":"declared_span","preview":null,
            "range":{"start":points[&start],"end":points[&end]}})
    };
    items
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let related: Vec<_> = d["related"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| json!({"role":r["role"],"location":range(&r["span"])}))
                .collect();
            json!({"index":i,"code":d["code"],"severity":d["severity"],"category":d["category"],
            "phase":d["phase"],"location":range(&d["primary_span"]),"related":related})
        })
        .collect()
}

pub(crate) fn project(request: &Value) -> Result<Value> {
    let report = agent_diagnostics::inspect_report(request, true)?;
    let source = request["source"].as_str().unwrap();
    let entries: Vec<_> = if report["diagnostic_schema"] == "atto-compiler-diagnostics-v4" {
        project_spans(source, report["diagnostics"].as_array().unwrap())
    } else {
        report["diagnostics"].as_array().unwrap().iter().enumerate().map(|(i,d)|
        json!({"index":i,"code":d["code"],"severity":d["severity"],"location":location(source,d)})).collect()
    };
    Ok(
        json!({"unit":report["compiler_identity"]["unit"],"source_sha256":report["source_sha256"],
        "outcome":report["outcome"],"diagnostics":entries,"position_encoding":"utf-16",
        "can_apply_fixes":false,"producer_authenticated":false}),
    )
}

pub(crate) const HISTORY: &str = "atto_index_diagnostic_history";

pub(crate) fn open_history(path: std::ffi::OsString) -> Result<Connection> {
    let db = Connection::open_with_flags(
        std::path::PathBuf::from(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(err)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(err)?;
    if db
        .query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))
        .map_err(err)?
        != crate::diagnostic_bank::ID
    {
        return Err("expected dedicated diagnostic database".into());
    }
    Ok(db)
}

// Return bounded metadata only. No source, messages, or arbitrary report JSON.
pub(crate) fn recent(db: &Connection, args: &Value) -> Result<Value> {
    let code = args["code"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or("invalid code")?;
    let backend = args["backend"].as_str();
    // Pre-v3 databases only have reports.code. New imports index every code.
    // Merge the two ordered ID streams without returning a report twice.
    let indexed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='diagnostic_codes')",
        [], |r| r.get(0)).map_err(err)?;
    let sql = if indexed {
        "SELECT id,unit,backend,source_sha FROM reports
         WHERE code=?1 AND (?2 IS NULL OR backend=?2)
         UNION ALL
         SELECT r.id,r.unit,r.backend,r.source_sha FROM diagnostic_codes c
         JOIN reports r ON r.id=c.report_id
         WHERE c.code=?1 AND r.code IS NOT ?1 AND (?2 IS NULL OR r.backend=?2)
         ORDER BY 1 DESC LIMIT 26"
    } else {
        "SELECT id,unit,backend,source_sha FROM reports
         WHERE code=?1 AND (?2 IS NULL OR backend=?2)
         ORDER BY id DESC LIMIT 26"
    };
    let mut q = db.prepare(sql).map_err(err)?;
    let mut rows = q.query(params![code, backend]).map_err(err)?;
    let mut results = Vec::new();
    let mut more = false;
    while let Some(r) = rows.next().map_err(err)? {
        if results.len() == 25 {
            more = true;
            break;
        }
        let unit: String = r.get(1).map_err(err)?;
        let owner: String = r.get(2).map_err(err)?;
        let sha: String = r.get(3).map_err(err)?;
        if unit.len() > 512 || owner.len() > 512 || sha.len() != 64 {
            return Err("invalid history metadata".into());
        }
        results.push(json!({"sequence":r.get::<_,i64>(0).map_err(err)?,"unit":unit,"backend":owner,"source_sha256":sha}));
    }
    Ok(
        json!({"history":results,"truncated":more,"freshness":"NOT_CHECKED","producer_authenticated":false}),
    )
}
