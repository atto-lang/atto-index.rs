//! Everything the index knows about one declaration, in one reply.

use super::*;

/// Declarations visited while looking for a way in from an entry point.
const MAX_REACH: usize = 600;

fn take(mut v: Vec<Value>, limit: usize) -> Value {
    let total = v.len();
    v.truncate(limit);
    json!({"total": total, "shown": v})
}

pub fn about(ix: &Index<'_>, target: &str, limit: usize) -> Result<Value> {
    let mut found = find_some(ix, target)?;
    let s = found.remove(0);
    let one = std::slice::from_ref(&s);
    let used: Vec<Value> = if s.callable() && s.name != "constructor" {
        calls(ix, one, true)?
    } else {
        let owner = if s.name == "constructor" { parent(ix, &s)? } else { None };
        let s = owner.as_ref().unwrap_or(&s);
        users(ix, s, use_kind(s))?
            .into_iter()
            .map(|(u, line)| edge(&u.qname, &s.qname, format!("{}:{line}", u.path), "source"))
            .collect()
    };
    let in_test: BTreeSet<String> = rows(
        ix.conn,
        "SELECT u.path FROM code_scans_v1 c JOIN units u ON u.id=c.unit_id WHERE c.is_test=1",
        [],
        |r| r.get(0),
    )?
    .into_iter()
    .collect();
    let (tests, callers): (Vec<Value>, Vec<Value>) = used.into_iter().partition(|e| {
        let at = e["at"].as_str().unwrap_or("");
        in_test.contains(at.rsplit_once(':').map_or(at, |x| x.0))
    });
    let (outcome, diagnostic): (String, Option<String>) = ix
        .conn
        .query_row("SELECT outcome, diagnostic FROM units WHERE id=?1", [s.unit_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(err)?;
    let mut v = json!({
        "target": s.full(),
        "also_named": take(found.iter().map(Sym::brief).collect(), 10),
        "file": {
            "path": s.path,
            "compiler": outcome,
            "diagnostic": diagnostic.and_then(|d| serde_json::from_str::<Value>(&d).ok()),
        },
        "used_by": take(callers, limit),
        "tests": take(tests, limit),
        "reached_from": reached_from(ix, &s)?,
        "signals": signals(ix, &s, limit)?,
        "note": "basis source means matched by name from source tokens: a candidate, not a resolved fact. An empty list means nothing was found in the indexed files, not that nothing exists.",
    });
    let (mut imports, mut imported_by) = (Vec::new(), Vec::new());
    for (from, to, raw, line) in import_edges(ix)? {
        let at = format!("{from}:{line}");
        if from == s.path {
            imports.push(json!({"module": raw, "file": to, "at": at}));
        } else if to.as_deref() == Some(s.path.as_str()) {
            imported_by.push(json!({"file": from, "at": at}));
        }
    }
    v["file"]["imports"] = take(imports, limit);
    v["file"]["imported_by"] = take(imported_by, limit);
    if s.callable() {
        v["calls"] = take(calls(ix, one, false)?, limit);
        let keys = facts_of(ix, one)?;
        v["effects"] = if keys.is_empty() {
            json!({"known": false, "why": "the compiler published no facts for this function"})
        } else {
            let direct = relations(ix, Some("effects"), Some(&s.at()), false, limit)?;
            json!({"known": true, "direct": direct["edges"]})
        };
        if let Some(owner) = parent(ix, &s)? {
            // The same method on every type that implements the owner.
            let mut other = Vec::new();
            for e in implements(ix, &owner.name, true)? {
                let name = format!("{}.{}", e["from"].as_str().unwrap_or(""), s.name);
                other.extend(find(ix, &name)?.iter().map(Sym::brief));
            }
            v["member_of"] = owner.brief();
            v["implementations"] = take(other, limit);
        }
    } else {
        v["members"] = take(
            rows(ix.conn, &format!("{SYM} WHERE s.unit_id=?1 AND s.parent=?2 ORDER BY s.line"), [s.unit_id, s.ordinal], sym)?
                .iter()
                .map(Sym::full)
                .collect(),
            limit,
        );
        v["implements"] = take(implements(ix, &s.name, false)?, limit);
        v["implementations"] = take(implements(ix, &s.name, true)?, limit);
    }
    let owner = if s.callable() { parent(ix, &s)? } else { Some(s.clone()) };
    if let Some(actor) = owner.filter(|o| matches!(o.kind.as_str(), "actor" | "supervisor")) {
        let races = crate::races::of_actor(ix.conn, &actor.path, &actor.name)?;
        if !races.is_empty() {
            v["races"] = take(races, limit);
        }
    }
    finish(ix, v)
}

/// The one declaration `about` describes: `(file, qualified name, kind)`.
pub fn identity(ix: &Index<'_>, target: &str) -> Result<(String, String, String)> {
    let s = find_some(ix, target)?.remove(0);
    Ok((s.path, s.qname, s.kind))
}

fn parent(ix: &Index<'_>, s: &Sym) -> Result<Option<Sym>> {
    let Some(p) = s.parent else { return Ok(None) };
    Ok(rows(ix.conn, &format!("{SYM} WHERE s.unit_id=?1 AND s.ordinal=?2"), [s.unit_id, p], sym)?.pop())
}

/// The shortest chain of uses from `main`, an actor's handler, and a test.
fn reached_from(ix: &Index<'_>, s: &Sym) -> Result<Value> {
    let mut seen: Vec<(Sym, Option<usize>)> = vec![(s.clone(), None)];
    let mut known: BTreeSet<(i64, i64)> = [(s.unit_id, s.ordinal)].into();
    let mut entry: BTreeMap<&str, usize> = BTreeMap::new();
    let mut i = 0;
    while i < seen.len() && seen.len() < MAX_REACH {
        crate::query_budget::check()?;
        let at = seen[i].0.clone();
        let owner = parent(ix, &at)?;
        let actor = owner.as_ref().is_some_and(|o| matches!(o.kind.as_str(), "actor" | "supervisor"));
        let handler = actor && at.callable() && (at.name.starts_with("on_") || at.name == "receive");
        if at.test {
            entry.entry("test").or_insert(i);
        } else if at.name == "main" && at.parent.is_none() {
            entry.entry("main").or_insert(i);
            i += 1; // Nothing in the program calls it.
            continue;
        } else if handler {
            entry.entry("actor").or_insert(i);
        }
        let mut up = if at.name == "constructor" { Vec::new() } else { users(ix, &at, use_kind(&at))? };
        // A handler or constructor runs because something names its owner.
        if let Some(o) = owner.filter(|_| handler || at.name == "constructor") {
            up.extend(users(ix, &o, "type")?);
        }
        for (u, _) in up {
            if known.insert((u.unit_id, u.ordinal)) {
                seen.push((u, Some(i)));
            }
        }
        i += 1;
    }
    let chain = |from: usize| {
        let (mut out, mut k) = (Vec::new(), Some(from));
        while let Some(n) = k {
            out.push(seen[n].0.brief());
            k = seen[n].1;
        }
        json!(out)
    };
    let complete = i == seen.len();
    let status = if entry.contains_key("main") || entry.contains_key("actor") {
        "reached"
    } else if !complete {
        "unknown"
    } else if entry.contains_key("test") {
        "only_from_tests"
    } else if s.visibility == "public" {
        "public_without_a_caller_in_the_index"
    } else {
        "no_caller_found"
    };
    Ok(json!({"status": status, "basis": "source", "search_complete": complete,
        "main": entry.get("main").map(|k| chain(*k)), "actor_handler": entry.get("actor").map(|k| chain(*k)),
        "test": entry.get("test").map(|k| chain(*k))}))
}

/// Logs, spans, config reads, raises and similar sites inside `s`, when the
/// operational signals layer is in this database.
fn signals(ix: &Index<'_>, s: &Sym, limit: usize) -> Result<Value> {
    let there: bool = ix
        .conn
        .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='op_sites_v1')", [], |r| r.get(0))
        .map_err(err)?;
    if !there {
        return Ok(json!({"known": false, "why": "this index has no operational signals (op_sites_v1)"}));
    }
    let found = rows(
        ix.conn,
        "SELECT kind, name, line, severity, template FROM op_sites_v1 WHERE unit_id=?1 AND line BETWEEN ?2 AND ?3 ORDER BY line, col",
        [s.unit_id, s.line, s.end_line],
        |r| {
            Ok(json!({"kind": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "at": format!("{}:{}", s.path, r.get::<_, i64>(2)?),
                "severity": r.get::<_, Option<i64>>(3)?, "template": r.get::<_, Option<String>>(4)?}))
        },
    )?;
    let mut v = take(found, limit);
    v["known"] = json!(true);
    v["basis"] = json!("source");
    Ok(v)
}
