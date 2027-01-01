//! Current diagnostics only. Candidate revision tables have no publication authority.
use crate::{err, facts::Unit, store::Store, update::hex_sha256, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const TOOL: &str = "atto_index_diagnostics";
pub(crate) const DDL: &str = "
CREATE INDEX IF NOT EXISTS diagnostic_exact_callers ON calls(unit_id,callee,fn,line,col)
 WHERE call_kind='call' AND certainty='EXACT' AND line>0;
CREATE TABLE IF NOT EXISTS diagnostic_exports (
  unit_id INTEGER PRIMARY KEY REFERENCES unit_fact_receipts(unit_id) ON DELETE CASCADE,
  package TEXT NOT NULL, namespace TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_diagnostic_package ON diagnostic_exports(package,namespace);
CREATE TABLE IF NOT EXISTS diagnostic_members (
  unit_id INTEGER NOT NULL REFERENCES unit_fact_receipts(unit_id) ON DELETE CASCADE,
  decl TEXT NOT NULL, package TEXT NOT NULL, namespace TEXT NOT NULL,
  fingerprints TEXT NOT NULL, receipt TEXT NOT NULL,
  PRIMARY KEY(unit_id,decl)
) WITHOUT ROWID;
CREATE VIEW IF NOT EXISTS diagnostic_resolved_members AS
SELECT m.unit_id,m.decl,m.fingerprints,m.receipt,
    coalesce(nullif(m.package,''),p.package,'') AS package,
    coalesce(nullif(m.namespace,''),p.namespace,'') AS namespace
FROM diagnostic_members m LEFT JOIN diagnostic_exports p ON m.unit_id=p.unit_id;
CREATE INDEX IF NOT EXISTS diagnostic_scope_lookup ON diagnostic_members(package,namespace,decl);
CREATE TABLE IF NOT EXISTS diagnostic_observations (
  unit_id INTEGER NOT NULL, decl TEXT NOT NULL, line INTEGER NOT NULL CHECK(line>=0),
  col INTEGER NOT NULL CHECK(col>=0), code TEXT NOT NULL,
  PRIMARY KEY(unit_id,line,col,code,decl),
  FOREIGN KEY(unit_id,decl) REFERENCES diagnostic_members(unit_id,decl) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS observed_code_lookup ON diagnostic_observations(code,unit_id,line);
CREATE TABLE IF NOT EXISTS diagnostic_sites (
  unit_id INTEGER NOT NULL, decl TEXT NOT NULL, line INTEGER NOT NULL CHECK(line>0),
  col INTEGER NOT NULL CHECK(col>=0), code TEXT NOT NULL, relation TEXT NOT NULL,
  PRIMARY KEY(unit_id,line,col,code,relation,decl),
  FOREIGN KEY(unit_id,decl) REFERENCES diagnostic_members(unit_id,decl) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS diagnostic_code_lookup ON diagnostic_sites(code,unit_id,line);
CREATE INDEX IF NOT EXISTS diagnostic_decl_lookup ON diagnostic_sites(unit_id,decl);";

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| {
            !s.is_empty() && s.trim() == *s && s.len() <= 256 && !s.chars().any(char::is_control)
        })
        .ok_or_else(|| format!("invalid diagnostic field {k}"))
}
fn closed(v: &Value, keys: &[&str]) -> Result<()> {
    if !v
        .as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
    {
        return Err("invalid diagnostic object or unknown field".into());
    }
    Ok(())
}
fn pos(v: &Value) -> Result<i64> {
    v.as_i64()
        .filter(|n| (1..=i64::from(u32::MAX)).contains(n))
        .ok_or_else(|| "invalid diagnostic position".into())
}

// Fact receipts attest the input. Before reusing an accepted unit, also
// reconcile its materialized declaration scopes and the actual reverse edges.
// A mismatch forces the normal transactional replacement path.
pub(crate) fn reusable(db: &Connection, unit: &Unit, receipt: &str) -> Result<bool> {
    if unit.outcome != "accepted" {
        return Ok(true);
    }
    let mut members = std::collections::BTreeMap::new();
    let mut expected = BTreeSet::new();
    for record in &unit.records {
        let Some(d) = record.get("diagnostic_index_v1") else { continue };
        let decl = crate::ingest::qualify(&unit.path, field(record, "id")?);
        let mut sites = BTreeSet::new();
        for site in d["sites"].as_array().ok_or("expected diagnostic sites")? {
            sites.insert((pos(&site["line"])?,
                site.get("col").map(pos).transpose()?.unwrap_or(0),
                field(site,"code")?.to_owned(), field(site,"relation")?.to_owned()));
        }
        let mut hashes = d["fingerprints"].clone();
        hashes["source"] = json!(unit.sha256);
        hashes["diagnostics"] = json!(hex_sha256(&serde_json::to_vec(&sites).map_err(err)?));
        members.insert(decl.clone(), (
            d["package"].as_str().unwrap_or_default(),
            d["namespace"].as_str().unwrap_or_default(),
            hashes,
        ));
        for (line,col,code,relation) in sites {
            expected.insert((decl.clone(),line,col,code,relation));
        }
    }
    let mut stmt = db.prepare_cached(
        "SELECT m.decl,m.package,m.namespace,m.receipt,m.fingerprints
         FROM diagnostic_members m WHERE m.unit_id=(SELECT id FROM units WHERE path=?1)"
    ).map_err(err)?;
    let mut rows = stmt.query([&unit.path]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let decl: String = row.get(0).map_err(err)?;
        let package: String = row.get(1).map_err(err)?;
        let namespace: String = row.get(2).map_err(err)?;
        let actual: String = row.get(3).map_err(err)?;
        let hashes: String = row.get(4).map_err(err)?;
        let Ok(hashes) = crate::strict_json::parse(&hashes) else { return Ok(false) };
        if members.remove(&decl) != Some((package.as_str(), namespace.as_str(), hashes))
            || actual != receipt
        {
            return Ok(false);
        }
    }
    if !members.is_empty() { return Ok(false); }
    let mut stmt = db.prepare_cached(
        "SELECT decl,line,col,code,relation FROM diagnostic_sites
         WHERE unit_id=(SELECT id FROM units WHERE path=?1)"
    ).map_err(err)?;
    let mut rows = stmt.query([&unit.path]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        if !expected.remove(&(row.get(0).map_err(err)?, row.get(1).map_err(err)?,
            row.get(2).map_err(err)?, row.get(3).map_err(err)?, row.get(4).map_err(err)?)) {
            return Ok(false);
        }
    }
    Ok(expected.is_empty())
}

pub(crate) fn ingest(
    db: &Connection,
    uid: i64,
    u: &Unit,
    source: Option<&str>,
    receipt: &str,
) -> Result<usize> {
    let mut count = 0usize;
    let mut lines = None;
    const MAX_ROWS: usize = 100_000;
    let mut input_rows = 0;
    let mut previous = db
        .prepare("SELECT decl FROM diagnostic_members WHERE unit_id=?1")
        .map_err(err)?
        .query_map([uid], |row| row.get::<_, String>(0))
        .map_err(err)?
        .collect::<rusqlite::Result<BTreeSet<_>>>()
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    for f in &u.records {
        let Some(d) = f.get("diagnostic_index_v1") else {
            continue;
        };
        if f["kind"] != "function" {
            return Err("diagnostic extension requires function".into());
        }
        closed(d, &["package", "namespace", "fingerprints", "sites"])?;
        let decl = crate::ingest::qualify(&u.path, field(f, "id")?);
        if !seen.insert(decl.clone()) {
            return Err("duplicate diagnostic member".into());
        }
        let (pkg, ns) = match (d.get("package"), d.get("namespace")) {
            (None, None) => ("", ""),
            (Some(_), Some(_)) => (field(d, "package")?, field(d, "namespace")?),
            _ => return Err("incomplete diagnostic scope".into()),
        };
        let sites = d["sites"].as_array().ok_or("expected diagnostic sites")?;
        // Charge duplicates before deduplication and borrow the producer array.
        input_rows += 1 + sites.len();
        if u.path.len() > 512 || sites.len() > 4096 || input_rows > MAX_ROWS {
            return Err("diagnostic input budget".into());
        }
        let mut hashes = d["fingerprints"].clone();
        if let Some(s) = source {
            if lines.is_none() {
                if hex_sha256(s.as_bytes()) != u.sha256 {
                    return Err("diagnostic source mismatch".into());
                }
                lines = Some(s.lines().count() as i64);
            }
        }
        closed(
            &hashes,
            &[
                "interface",
                "implementation",
                "ownership",
                "effects",
                "lookup",
            ],
        )?;
        for h in hashes.as_object().ok_or("expected fingerprints")?.values() {
            crate::error_query::digest(h.as_str().ok_or("invalid fingerprint")?)?;
        }
        let mut unique = BTreeSet::new();
        for site in sites {
            closed(site, &["line", "col", "code", "relation"])?;
            let line = pos(&site["line"])?;
            let col = site.get("col").map(pos).transpose()?.unwrap_or(0);
            let rel = field(site, "relation")?;
            if line > u.lines || lines.is_some_and(|n| line > n) {
                return Err("diagnostic outside unit".into());
            }
            if line < pos(&f["line"])?
                || line > pos(&f["end_line"])?
                || !matches!(
                    rel,
                    "defines"
                        | "emits"
                        | "may_trigger"
                        | "propagates"
                        | "handles"
                        | "translates"
                        | "tests"
                )
            {
                return Err("invalid diagnostic relation or function span".into());
            }
            unique.insert((line, col, field(site, "code")?.to_owned(), rel.to_owned()));
        }
        hashes["source"] = json!(u.sha256);
        hashes["diagnostics"] = json!(hex_sha256(&serde_json::to_vec(&unique).map_err(err)?));
        count += db
            .execute(
                "INSERT INTO diagnostic_members VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(unit_id,decl) DO UPDATE SET package=excluded.package,
                 namespace=excluded.namespace,fingerprints=excluded.fingerprints,receipt=excluded.receipt",
                params![uid, decl, pkg, ns, hashes.to_string(), receipt],
            )
            .map_err(err)?;
        // Compare actual rows. A matching digest alone cannot repair a missing edge.
        if previous.remove(&decl) {
            let mut read = db
                .prepare_cached(
                    "SELECT line,col,code,relation FROM diagnostic_sites
                WHERE unit_id=?1 AND decl=?2",
                )
                .map_err(err)?;
            let mut old = read.query(params![uid, decl]).map_err(err)?;
            let mut remove = db
                .prepare_cached(
                    "DELETE FROM diagnostic_sites WHERE unit_id=?1 AND decl=?2
                AND line=?3 AND col=?4 AND code=?5 AND relation=?6",
                )
                .map_err(err)?;
            let mut stale = Vec::new();
            while let Some(row) = old.next().map_err(err)? {
                let line: i64 = row.get(0).map_err(err)?;
                let col: i64 = row.get(1).map_err(err)?;
                let code: String = row.get(2).map_err(err)?;
                let rel: String = row.get(3).map_err(err)?;
                let edge = (line, col, code, rel);
                if !unique.remove(&edge) {
                    stale.push(edge);
                }
            }
            drop(old);
            for (line, col, code, rel) in stale {
                remove
                    .execute(params![uid, decl, line, col, code, rel])
                    .map_err(err)?;
            }
        }
        let mut stmt = db
            .prepare_cached("INSERT INTO diagnostic_sites VALUES(?1,?2,?3,?4,?5,?6)")
            .map_err(err)?;
        for (line, col, code, rel) in unique {
            count += stmt
                .execute(params![uid, decl, line, col, code, rel])
                .map_err(err)?;
        }
    }
    for decl in previous {
        db.execute(
            "DELETE FROM diagnostic_members WHERE unit_id=?1 AND decl=?2",
            params![uid, decl],
        )
        .map_err(err)?;
    }
    // Native v1 rejection evidence can occur on a function and on the unit
    // header. Prefer the declaration for identical observations. A zero line
    // is explicitly unlocated and can only match reverse queries.
    if u.outcome == "rejected" {
        let mut observed = BTreeSet::new();
        let functions = u
            .records
            .iter()
            .filter(|f| f["kind"] == "function" && !f["rejected"].is_null())
            .map(|f| (Some(f), &f["rejected"]));
        for (owner, d) in functions.chain(u.diagnostic.iter().map(|d| (None, d))) {
            let Ok(code) = field(d, "code") else { continue };
            let Some(line) = d["line"].as_i64().filter(|l| *l >= 0 && *l <= u.lines) else {
                continue;
            };
            let col = pos(&d["col"]).unwrap_or(0);
            if owner.is_none() && observed.contains(&(line, col, code)) {
                continue;
            }
            observed.insert((line, col, code));
            if u.path.len() > 512 || count >= MAX_ROWS {
                return Err("diagnostic observation budget".into());
            }
            if let Some(s) = source {
                if lines.is_none() {
                    if hex_sha256(s.as_bytes()) != u.sha256 {
                        return Err("diagnostic source mismatch".into());
                    }
                    lines = Some(s.lines().count() as i64);
                }
                if lines.is_some_and(|n| line > n) {
                    continue;
                }
            }
            let key = match owner {
                Some(f) => crate::ingest::qualify(&u.path, field(f, "id")?),
                None => String::new(),
            };
            let hashes = json!({"source":u.sha256});
            count += db
                .execute(
                    "INSERT INTO diagnostic_members VALUES(?1,?2,'','',?3,?4)
                ON CONFLICT(unit_id,decl) DO NOTHING",
                    params![uid, key, hashes.to_string(), receipt],
                )
                .map_err(err)?;
            if count >= MAX_ROWS {
                return Err("diagnostic observation budget".into());
            }
            count += db
                .execute(
                    "INSERT INTO diagnostic_observations VALUES(?1,?2,?3,?4,?5)",
                    params![uid, key, line, col, code],
                )
                .map_err(err)?;
        }
    }
    Ok(count)
}

pub fn tool() -> Value {
    json!({"name":TOOL,"description":"Partial compiler diagnostics by code or by unit and line. Pin generation for subsequent pages.",
        "inputSchema":{"type":"object","additionalProperties":false,"properties":{
            "code":{"type":"string"},"unit":{"type":"string"},"line":{"type":"integer","minimum":1},
            "package":{"type":"string"},"namespace":{"type":"string"},"actor":{"type":"string"},"transitive":{"type":"boolean"},
            "source_sha256":{"type":"string","description":"Require this indexed document revision for a line query and request UTF-16 points"},
            "generation":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},
            "limit":{"type":"integer","minimum":1,"maximum":100}},
            "oneOf":[{"required":["code"]},{"required":["unit","line"]}]}})
}

pub fn admit(a: &Value) -> Result<()> {
    closed(
        a,
        &[
            "unit",
            "line",
            "code",
            "package",
            "namespace",
            "actor",
            "transitive",
            "source_sha256",
            "generation",
            "offset",
            "limit",
        ],
    )?;
    match (a.get("unit"), a.get("line"), a.get("code")) {
        (Some(Value::String(p)), Some(l), None) if p.len() <= 512 => {
            crate::facts::validate_unit_path(p)?;
            pos(l)?;
        }
        (None, None, Some(_)) => {
            field(a, "code")?;
        }
        _ => return Err("supply code or unit and line".into()),
    }
    if let Some(pin) = a.get("source_sha256") {
        if a.get("unit").is_none() {
            return Err("document pin requires unit and line".into());
        }
        crate::error_query::digest(pin.as_str().ok_or("invalid document digest")?)?;
    }
    for k in ["package", "namespace", "actor"] {
        if a.get(k).is_some() {
            field(a, k)?;
        }
    }
    for k in ["offset", "limit", "generation"] {
        if let Some(v) = a.get(k) {
            let n = v.as_i64().ok_or("invalid integer")?;
            if n < 0
                || (k == "limit" && !(1..=100).contains(&n))
                || (k == "offset" && n > 0 && a.get("generation").is_none())
            {
                return Err("invalid or unpinned page".into());
            }
        }
    }
    if a.get("transitive").is_some_and(|v| !v.is_boolean()) {
        return Err("invalid transitive flag".into());
    }
    Ok(())
}

/// The MCP dispatcher owns the statement budget and this function owns the snapshot.
pub(crate) fn query(store: &Store, a: &Value) -> Result<Value> {
    admit(a)?;
    let path = a["unit"].as_str();
    let code = a["code"].as_str();
    let offset = a["offset"].as_i64().unwrap_or(0);
    let limit = a["limit"].as_i64().unwrap_or(50);
    let transitive = a["transitive"] == true;
    store.read_snapshot(|s|{
        let generation=s.generation()?;
        if a["generation"].as_i64().is_some_and(|g|g!=generation){return Err("stale generation".into());}
        // Check even empty pages: an empty stale result must never clear editor warnings.
        let pin = a["source_sha256"].as_str();
        let document = if let Some(hash) = pin {
            let text: String = s.conn.query_row(
                "SELECT source FROM units WHERE path=?1 AND sha256=?2 AND length(CAST(source AS BLOB))<=16777216",
                params![path,hash], |r| r.get(0)).map_err(|_|"document changed or unavailable")?;
            if hex_sha256(text.as_bytes()) != hash {
                return Err("source bytes disagree with document digest".into());
            }
            Some(text)
        } else { None };
        // Recursion stays inside a unit. Restrict eligible units, never just
        // the seed declarations: callers can live in a different namespace.
        let seed=if code.is_some() && a.get("package").is_some() {
            if a.get("namespace").is_some() {
                "WHERE code=:code AND unit_id IN (
                 SELECT unit_id FROM diagnostic_exports WHERE package=:pkg AND namespace=:ns
                 UNION SELECT unit_id FROM diagnostic_members WHERE package=:pkg AND namespace=:ns)"
            } else {
                "WHERE code=:code AND unit_id IN (
                 SELECT unit_id FROM diagnostic_exports WHERE package=:pkg
                 UNION SELECT unit_id FROM diagnostic_members WHERE package=:pkg)"
            }
        } else if code.is_some() {"WHERE code=:code"} else if transitive {
            "WHERE unit_id=(SELECT id FROM units WHERE path=:path)"
        } else {"WHERE unit_id=(SELECT id FROM units WHERE path=:path) AND line=:line"};
        let step=if transitive {
            "UNION SELECT c.unit_id,c.fn,c.line,c.col,w.code,'candidate_call'
             FROM walk w JOIN calls c INDEXED BY diagnostic_exact_callers ON c.unit_id=w.unit_id AND c.callee=w.decl
             WHERE w.relation IN ('emits','may_trigger','propagates','candidate_call')
             AND c.call_kind='call' AND c.certainty='EXACT' AND c.line>0"
        } else {""};
        let sql=format!("WITH RECURSIVE walk(unit_id,decl,line,col,code,relation) AS (
            SELECT unit_id,decl,line,col,code,relation FROM diagnostic_sites {seed}
            UNION ALL SELECT unit_id,decl,line,col,code,'observed' FROM diagnostic_observations {seed}
            {step})
            SELECT u.path,w.line,w.col,w.code,w.relation,w.decl,m.package,m.namespace,
                   u.sha256,u.compiler,r.fact_sha256,m.receipt,m.fingerprints,
                   CASE WHEN substr(f.owner,1,6)='actor:' THEN substr(f.owner,7) END AS actor_name
            FROM walk w JOIN units u ON u.id=w.unit_id
            JOIN unit_fact_receipts r ON r.unit_id=u.id
            JOIN diagnostic_resolved_members m ON m.unit_id=u.id AND m.decl=w.decl
            LEFT JOIN functions f ON f.key=w.decl AND f.unit_id=w.unit_id
            WHERE (:actor IS NULL OR f.owner='actor:'||:actor)
            AND (:path IS NULL OR (u.path=:path AND w.line=:line))
            AND (:code IS NULL OR w.code=:code)
            AND (:pkg IS NULL OR m.package=:pkg) AND (:ns IS NULL OR m.namespace=:ns)
            ORDER BY u.path,w.line,w.col,w.code,w.relation,w.decl LIMIT :lim OFFSET :off");
        let mut st=s.conn.prepare(&sql).map_err(err)?;
        let mut rows=st.query(rusqlite::named_params!{":code":code,":path":path,":line":a["line"].as_i64(),
            ":actor":a["actor"].as_str(),":pkg":a["package"].as_str(),":ns":a["namespace"].as_str(),":lim":limit+1,":off":offset}).map_err(err)?;
        let mut items=vec![];
        let mut next=None;
        while let Some(r)=rows.next().map_err(err)? {
            let string=|i:usize|r.get::<_,String>(i).map_err(err);
            if string(10)?!=string(11)? {return Err("stale diagnostic receipt".into());}
            if items.len()==limit as usize {next=Some(offset+limit);break;}
            let hashes:Value=crate::strict_json::parse(&string(12)?).map_err(err)?;
            if hashes["source"]!=string(8)? {return Err("stale diagnostic source".into());}
            let relation = string(4)?;
            let basis = match relation.as_str() {
                "observed" => "compiler_rejection",
                "candidate_call" => "structural_candidate",
                _ => "compiler_site",
            };
            items.push(json!({"basis":basis,"unit":string(0)?,"line":Some(r.get::<_,i64>(1).map_err(err)?).filter(|v|*v>0),
                "col":r.get::<_,i64>(2).map_err(err)?,"code":string(3)?,"relation":relation,
                "declaration":string(5)?,"package":string(6)?,"namespace":string(7)?,
                "actor":r.get::<_,Option<String>>(13).map_err(err)?,
                "compiler":string(9)?,"receipt":string(10)?,"fingerprints":hashes}));
        }
        if let Some(text) = document {
            // Rust positions count Unicode scalar values. Convert only the requested
            // columns in one pass. Other producers may use different conventions.
            let line = a["line"].as_u64().unwrap() - 1;
            let mut wanted: BTreeSet<u64> = items.iter().filter_map(|v| v["col"].as_u64()).collect();
            let mut points = std::collections::BTreeMap::new();
            if let Some(row) = text.split('\n').nth(line as usize) {
                let row = row.strip_suffix('\r').unwrap_or(row);
                if !text.replace("\r\n", "").contains('\r') && !text.starts_with('\u{feff}') {
                    let mut utf16 = 0;
                    for (i, ch) in row.chars().enumerate() {
                        let column = i as u64 + 1;
                        if wanted.remove(&column) { points.insert(column, utf16); }
                        if wanted.is_empty() { break; }
                        utf16 += ch.len_utf16();
                    }
                }
            }
            for item in &mut items {
                let location = if item["compiler"] == "atto-source.rs" {
                    item["col"].as_u64().and_then(|c| points.get(&c))
                        .map(|c| json!({"line":line,"character":c}))
                } else { None };
                item["utf16_position"] = location.unwrap_or(Value::Null);
            }
        }
        let out=json!({"generation":generation,"complete":false,"proof_available":false,
            "unknown_remainder":true,"items":items,"next_offset":next});
        if out.to_string().len()>262144 {return Err("reduce diagnostic page size".into());}
        Ok(out)
    })
}
