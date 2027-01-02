//! Independent impact analysis over trusted, completed --build-scalar receipts.
//! Only compare actual direct calls. A downstream module's newly checked
//! declarations decide whether propagation continues beyond that module.
use super::*;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
type Exports = BTreeMap<String, Fingerprints>;
type Calls = BTreeMap<String, BTreeSet<String>>;

pub(super) fn read(path: &str) -> Result<String> {
    read_bounded(path, MAX_BYTES)
}

fn digest(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .ok_or_else(|| "invalid build digest".into())
}

struct Unit {
    row: Value,
    calls: Calls,
    exports: Exports,
    direct: BTreeSet<String>,
}
struct Graph {
    compiler: String,
    target: String,
    units: BTreeMap<String, Unit>,
}

fn graph(text: &str) -> Result<Graph> {
    if text.len() as u64 > MAX_BYTES {
        return Err("receipt too large".into());
    }
    let v = strict_json::parse(text).map_err(crate::err)?;
    if v["schema"] != "atto-scalar-build-v1" || v.as_object().map(|o| o.len()) != Some(4) {
        return Err("invalid build schema".into());
    }
    let compiler = digest(&v["compiler_sha256"])?.to_owned();
    digest(&v["program_sha256"])?;
    let rows = v["units"]
        .as_object()
        .filter(|r| r.contains_key("app") && (2..=17).contains(&r.len()))
        .ok_or("invalid scalar unit inventory")?;
    let mut units = BTreeMap::new();
    let mut pins = BTreeMap::new();
    let mut target = String::new();
    for (id, row) in rows {
        let fields = row.as_object().ok_or("invalid unit")?;
        if fields.len() != 8
            || ![
                "action",
                "source_sha256",
                "input_sha256",
                "object_sha256",
                "pin",
                "requires",
                "calls",
                "declarations",
            ]
            .iter()
            .all(|k| fields.contains_key(*k))
        {
            return Err("unexpected unit fields".into());
        }
        digest(&row["object_sha256"])?;
        let exports = if id == "app" {
            if !row["pin"].is_null() || !row["declarations"].is_null() {
                return Err("invalid app metadata".into());
            }
            Exports::new()
        } else {
            let (identity, decls) = report(&row["declarations"].to_string())?;
            let parts = identity.as_array().ok_or("invalid module identity")?;
            let mut key = Vec::new();
            for part in &parts[..3] {
                key.push(
                    part.as_str()
                        .filter(|s| !s.is_empty() && !s.contains(':'))
                        .ok_or("invalid build identity")?,
                );
            }
            if key.join(":") != *id || pins.insert(digest(&row["pin"])?, id.clone()).is_some() {
                return Err("misidentified or duplicate module".into());
            }
            let triple = parts[3].as_str().ok_or("missing target")?;
            if !target.is_empty() && target != triple {
                return Err("mixed build targets".into());
            }
            target = triple.into();
            decls
        };
        let mut calls = Calls::new();
        match row["action"].as_str() {
            Some("external")
                if id != "app"
                    && row["calls"].is_null()
                    && row["source_sha256"].is_null()
                    && row["input_sha256"].is_null() => {}
            Some("compiled" | "reused") => {
                digest(&row["source_sha256"])?;
                digest(&row["input_sha256"])?;
                let mut count = 0;
                for (provider, names) in row["calls"].as_object().ok_or("invalid build calls")? {
                    let names = names
                        .as_array()
                        .filter(|a| !a.is_empty())
                        .ok_or("empty call set")?;
                    count += names.len();
                    if count > 128 {
                        return Err("too many imported calls".into());
                    }
                    for name in names {
                        if !calls
                            .entry(provider.clone())
                            .or_default()
                            .insert(name.as_str().ok_or("invalid call name")?.into())
                        {
                            return Err("duplicate call".into());
                        }
                    }
                }
            }
            _ => return Err("invalid scalar build action".into()),
        }
        units.insert(
            id.clone(),
            Unit {
                row: row.clone(),
                calls,
                exports,
                direct: BTreeSet::new(),
            },
        );
    }
    for unit in units.values_mut() {
        let deps = unit.row["requires"]
            .as_array()
            .filter(|a| a.len() <= 16)
            .ok_or("invalid dependencies")?;
        let mut prev = "";
        for dep in deps {
            let pin = digest(dep)?;
            if pin <= prev {
                return Err("duplicate or unordered dependencies".into());
            }
            prev = pin;
            unit.direct
                .insert(pins.get(pin).ok_or("missing dependency")?.clone());
        }
    }
    for unit in units.values() {
        for (callee, names) in &unit.calls {
            if !unit.direct.contains(callee)
                || !names
                    .iter()
                    .all(|name| units[callee].exports.contains_key(name))
            {
                return Err("call outside direct exports".into());
            }
        }
    }
    fn visit<'a>(
        id: &'a str,
        units: &'a BTreeMap<String, Unit>,
        stack: &mut BTreeSet<&'a str>,
        done: &mut BTreeSet<&'a str>,
    ) -> Result<()> {
        if done.contains(id) {
            return Ok(());
        }
        if !stack.insert(id) {
            return Err("cyclic scalar graph".into());
        }
        for dep in &units[id].direct {
            visit(dep, units, stack, done)?;
        }
        stack.remove(id);
        done.insert(id);
        Ok(())
    }
    let mut reached = BTreeSet::new();
    visit("app", &units, &mut BTreeSet::new(), &mut reached)?;
    if reached.len() != units.len() {
        return Err("unreachable build unit".into());
    }
    Ok(Graph {
        compiler,
        target,
        units,
    })
}

pub(super) fn compare(before: &str, after: &str) -> Result<Value> {
    let a = graph(before)?;
    let b = graph(after)?;
    let mut recheck = BTreeSet::new();
    let mut recompile = BTreeSet::new();
    let mut refresh = BTreeSet::new();
    let mut external = BTreeSet::new();
    let removed: Vec<_> = a
        .units
        .keys()
        .filter(|k| !b.units.contains_key(*k))
        .collect();
    let mut relink = !removed.is_empty();
    for (id, next) in &b.units {
        let old = a.units.get(id);
        let changed = old.is_none_or(|u| {
            u.row["object_sha256"] != next.row["object_sha256"] || u.row["pin"] != next.row["pin"]
        });
        relink |= changed;
        if next.row["action"] == "external" {
            if changed {
                external.insert(id);
            }
            continue;
        }
        let Some(old) = old else {
            recheck.insert(id);
            recompile.insert(id);
            continue;
        };
        if old.row["requires"] != next.row["requires"] {
            refresh.insert(id);
        }
        if a.compiler != b.compiler
            || a.target != b.target
            || old.row["source_sha256"] != next.row["source_sha256"]
            || old.calls != next.calls
            || old.direct != next.direct
        {
            recheck.insert(id);
        }
        if old.row["input_sha256"] != next.row["input_sha256"] {
            recompile.insert(id);
        }
        for (callee, names) in &old.calls {
            for name in names {
                let was = &a.units[callee].exports[name];
                let now = b.units.get(callee).and_then(|m| m.exports.get(name));
                if now.is_none_or(|fp| fp.interface != was.interface) {
                    recheck.insert(id);
                }
                if now.is_none_or(|fp| fp.implementation != was.implementation) {
                    recompile.insert(id);
                }
            }
        }
    }
    recompile.extend(&recheck);
    Ok(
        json!({"schema":"atto-scalar-graph-impact-v1","recheck":recheck,"recompile":recompile,
        "refresh_pins":refresh,"removed":removed,"external_changes":external,"relink":relink||!recompile.is_empty()}),
    )
}

pub(super) fn save(db: &str, text: &str) -> Result<Value> {
    graph(text)?;
    let id = hex_sha256(text.as_bytes());
    let mut conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )
    .map_err(crate::err)?;
    let tx = conn.transaction().map_err(crate::err)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS scalar_builds_v1 (id TEXT PRIMARY KEY, receipt TEXT NOT NULL) STRICT;").map_err(crate::err)?;
    tx.execute(
        "INSERT INTO scalar_builds_v1 (id,receipt) VALUES (?1,?2) ON CONFLICT(id) DO NOTHING",
        rusqlite::params![id, text],
    )
    .map_err(crate::err)?;
    fetch(&tx, &id)?;
    tx.commit().map_err(crate::err)?;
    Ok(json!({"schema":"atto-scalar-build-snapshot-v1","snapshot":id}))
}

fn fetch(conn: &Connection, id: &str) -> Result<String> {
    let text: String = conn
        .query_row(
            "SELECT receipt FROM scalar_builds_v1
         WHERE id=?1 AND length(CAST(receipt AS BLOB))<=?2",
            rusqlite::params![id, MAX_BYTES],
            |r| r.get(0),
        )
        .map_err(crate::err)?;
    if hex_sha256(text.as_bytes()) != id {
        return Err("build receipt digest mismatch".into());
    }
    Ok(text)
}

pub(super) fn load(db: &str, id: &str) -> Result<String> {
    let conn =
        Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(crate::err)?;
    fetch(&conn, id)
}
