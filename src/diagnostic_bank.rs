//! Pinned catalog and opt-in diagnostic history, separate from semantic facts.
use crate::{agent_diagnostics, err, Result};
use rusqlite::{params, Connection, OpenFlags};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Read, sync::OnceLock};

const BANK: &str = include_str!("diagnostics.json");
fn bank() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| crate::strict_json::parse(BANK).expect("checked diagnostic bank"))
}
fn lookup(code: &str, backend: Option<&str>) -> Value {
    let b = bank();
    let key = backend
        .and_then(|k| b["aliases"][k][code].as_str())
        .unwrap_or(code);
    let d = &b["definitions"][key];
    let status = match d["owner"].as_str() {
        None => "unregistered",
        Some(owner) if owner != "shared" && backend.is_some_and(|x| x != owner) => "wrong_backend",
        _ => "registered",
    };
    json!({"reported":code,"status":status,"definition":if status=="registered"{d}else{&Value::Null}})
}
/// Database-free catalog lookup. Never accept a client-selected history path.
pub(crate) fn explain(args: &Value) -> Result<Value> {
    let obj = args.as_object().ok_or("expected diagnostic arguments")?;
    if obj.keys().any(|k| !matches!(k.as_str(), "code" | "owner")) {
        return Err("unknown diagnostic argument".into());
    }
    let code = args["code"].as_str().ok_or("expected diagnostic code")?;
    if code.len() > 128 || !matches!(code.split('_').next(), Some("E" | "W" | "N" | "H" | "ICE"))
        || !code.contains('_') || code.split('_').any(|part| part.is_empty()
            || !part.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())) {
        return Err("invalid diagnostic code".into());
    }
    let owner = match obj.get("owner") {
        None => None,
        Some(v) => Some(v.as_str().filter(|k| bank()["revisions"].get(*k).is_some())
            .ok_or("unknown catalog owner")?),
    };
    Ok(lookup(code, owner))
}

pub(crate) const ID: i64 = 0x41544431;
fn publish(db: &mut Connection, input: &str) -> Result<Value> {
    ingest(db, input, false)
}

fn ingest(db: &mut Connection, input: &str, audit: bool) -> Result<Value> {
    if input.is_empty() || input.len() > 4194304 {
        return Err("expected 1..4194304 bytes".into());
    }
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let id: i64 = tx
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(err)?;
    if id == 0
        && tx
            .query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(err)?
            == 0
    {
        tx.pragma_update(None, "application_id", ID).map_err(err)?;
        tx.execute_batch("CREATE TABLE reports(id INTEGER PRIMARY KEY, backend TEXT NOT NULL, unit TEXT NOT NULL, source_sha TEXT NOT NULL, code TEXT, report TEXT NOT NULL);
 CREATE INDEX by_code ON reports(code,id);
 CREATE INDEX by_unit ON reports(unit,backend,id);").map_err(err)?;
    } else if id != ID {
        return Err("expected dedicated diagnostic history database".into());
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS diagnostic_codes(
        code TEXT NOT NULL, report_id INTEGER NOT NULL REFERENCES reports(id),
        PRIMARY KEY(code,report_id)) WITHOUT ROWID;",
    )
    .map_err(err)?;
    let mut count = 0;
    let mut diagnostics = 0;
    let digest = format!("{:x}", Sha256::digest(BANK.as_bytes()));
    for line in input.lines() {
        if count >= 1024 {
            return Err("too many reports".into());
        }
        if line.len() > 512 * 1024 {
            return Err("diagnostic request exceeds 512 KiB".into());
        }
        let request = crate::strict_json::parse(line).map_err(err)?;
        let mut report = agent_diagnostics::inspect_report(&request, true)?;
        let backend = report["compiler_identity"]["backend"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut keys = std::collections::BTreeSet::new();
        let mut matches = Vec::new();
        for item in report["diagnostics"].as_array().unwrap() {
            let code = item["code"].as_str().unwrap();
            // The Rust source compiler also targets Wasm. Use its extension
            // namespace while preserving the actual backend in history.
            let owner = if report["compiler_identity"]["compiler"] == "atto-source.rs"
                && backend == "wasm"
            {
                "rs"
            } else {
                &backend
            };
            let found = lookup(code, Some(owner));
            diagnostics += 1;
            if audit
                && (found["status"] != "registered"
                    || found["definition"]["severity"] != item["severity"])
            {
                return Err(format!(
                    "report {} diagnostic {}: {} or severity mismatch ({})",
                    count + 1,
                    matches.len() + 1,
                    found["status"],
                    serde_json::to_string(code).map_err(err)?
                ));
            }
            if found["status"] != "wrong_backend" {
                keys.insert(
                    found["definition"]["code"]
                        .as_str()
                        .unwrap_or(code)
                        .to_owned(),
                );
            }
            matches.push(found);
        }
        if matches!(report["diagnostic_schema"].as_str(), Some("atto-compiler-diagnostics-v3" | "atto-compiler-diagnostics-v4")) {
            report["catalog_entries"] = Value::Array(matches);
        } else if let Some(found) = matches.pop() {
            report["catalog"] = found;
        }
        report["bank_sha256"] = json!(digest);
        let key = keys.first();
        tx.execute(
            "INSERT INTO reports(backend,unit,source_sha,code,report) VALUES(?,?,?,?,?)",
            params![
                backend,
                report["compiler_identity"]["unit"].as_str(),
                report["source_sha256"].as_str(),
                key,
                report.to_string()
            ],
        )
        .map_err(err)?;
        let id = tx.last_insert_rowid();
        for code in keys {
            tx.execute(
                "INSERT INTO diagnostic_codes(code,report_id) VALUES(?,?)",
                params![code, id],
            )
            .map_err(err)?;
        }
        count += 1;
    }
    if audit {
        if diagnostics == 0 {
            return Err("no emitted diagnostics to audit".into());
        }
        tx.rollback().map_err(err)?;
        return Ok(
            json!({"reports_checked":count,"diagnostics_checked":diagnostics,
            "bank_sha256":digest,"producer_authenticated":false,"scope":"catalog membership and declared severity only"}),
        );
    }
    tx.commit().map_err(err)?;
    Ok(json!({"reports_added":count,"producer_authenticated":false}))
}
fn history(db: &Connection, filter: Option<&str>, backend: Option<&str>) -> Result<Value> {
    if db
        .query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))
        .map_err(err)?
        != ID
    {
        return Err("wrong database".into());
    }
    let indexed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='diagnostic_codes')",[],|r|r.get(0)).map_err(err)?;
    let sql = if indexed {
        "SELECT id,report FROM reports WHERE (?2 IS NULL OR backend=?2)
         AND (?1 IS NULL OR code=?1 OR EXISTS (
           SELECT 1 FROM diagnostic_codes WHERE report_id=reports.id AND code=?1))
         ORDER BY id DESC LIMIT 101"
    } else {
        "SELECT id,report FROM reports WHERE (?2 IS NULL OR backend=?2)
         AND (?1 IS NULL OR code=?1) ORDER BY id DESC LIMIT 101"
    };
    let mut q = db.prepare(sql).map_err(err)?;
    let mut rows = q.query(params![filter, backend]).map_err(err)?;
    let mut reports = vec![];
    let mut more = false;
    while let Some(r) = rows.next().map_err(err)? {
        if reports.len() == 100 {
            more = true;
            break;
        }
        let raw: String = r.get(1).map_err(err)?;
        let report = crate::strict_json::parse(&raw).map_err(err)?;
        reports.push(json!({"sequence":r.get::<_,i64>(0).map_err(err)?,"inspection":report}));
    }
    Ok(
        json!({"history":reports,"truncated":more,"freshness":"NOT_CHECKED","producer_authenticated":false}),
    )
}
pub fn command(args: &[String]) -> Result<Value> {
    const USAGE:&str="diagnostics editor < request.json | list | explain CODE [BACKEND] | audit < requests.jsonl | import DB < requests.jsonl | history DB [CODE] [--backend NAME]";
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["editor"] => {
            let mut s = String::new();
            std::io::stdin().lock().take(524289).read_to_string(&mut s).map_err(err)?;
            if s.len()>524288 {return Err("editor request exceeds 512 KiB".into());}
            crate::diagnostic_editor::project(&crate::strict_json::parse(&s).map_err(err)?)
        }
        ["list"] => Ok(bank().clone()),
        ["explain", code] => Ok(lookup(code, None)),
        ["explain", code, owner] => Ok(lookup(code, Some(owner))),
        ["audit"] | ["import", _] => {
            let mut s = String::new();
            std::io::stdin()
                .lock()
                .take(4194305)
                .read_to_string(&mut s)
                .map_err(err)?;
            if args[0] == "audit" {
                ingest(&mut Connection::open_in_memory().map_err(err)?, &s, true)
            } else {
                publish(&mut Connection::open(args[1]).map_err(err)?, &s)
            }
        }
        ["history", path, rest @ ..] => {
            let (code, backend) = match rest {
                [] => (None, None),
                [code] if !code.starts_with("--") => (Some(*code), None),
                ["--backend", name] if !name.is_empty() => (None, Some(*name)),
                [code, "--backend", name] if !code.starts_with("--") && !name.is_empty() => {
                    (Some(*code), Some(*name))
                }
                _ => return Err(USAGE.into()),
            };
            history(
                &Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(err)?,
                code,
                backend,
            )
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(code: Option<&str>) -> String {
        let identity = json!({"backend":"java","unit":"x.atto","target":"jvm","compiler":"attoc","compiler_version":"1","compiler_git_sha":"a".repeat(40),"source_sha256":format!("{:x}",Sha256::digest(b"x"))});
        let mut report = identity.clone();
        report["schema"] = json!("atto-compiler-diagnostics-v2");
        report["profile_compliance"] = json!("NOT_VERIFIED");
        report["outcome"] = json!(if code.is_some() {
            "rejected"
        } else {
            "accepted"
        });
        report["diagnostics"]=json!(code.into_iter().map(|c|json!({"code":c,"severity":"error","message":"untrusted","precision":"unknown","position":null,"expected":null,"actual":null,"fixes":[],"rule":null})).collect::<Vec<_>>());
        json!({"report":report,"expected":identity,"source":"x"}).to_string()
    }
    #[test]
    fn all_codes_and_aliases() {
        assert_eq!(
            format!("{:x}", Sha256::digest(BANK.as_bytes())),
            "feffd06d977afd345f523af1033d6264a6c83dc5760b65e95be25d1faff043fb"
        );
        for (k, v) in bank()["definitions"].as_object().unwrap() {
            let owner = v["owner"].as_str().unwrap();
            assert_eq!(&lookup(k, Some(owner))["definition"], v);
            if let Some(old) = v["legacy"].as_str() {
                assert_eq!(&lookup(old, Some(owner))["definition"], v);
            }
        }
        for owner in ["rs", "llvm"] {
            let canonical = format!("E_{}_UNBOUND", owner.to_uppercase());
            assert_eq!(lookup("E_UNBOUND", Some(owner))["definition"]["code"], canonical);
        }
        assert_eq!(lookup("E_GUARD", Some("rs"))["status"], "unregistered");
        assert_eq!(
            lookup("E_JAVA_GUARD", Some("rs"))["status"],
            "wrong_backend"
        );
        assert_eq!(lookup("E_MOVED", Some("llvm"))["status"], "registered");
    }
    #[test]
    fn accepted_and_rejected_are_history_only() {
        let mut db = Connection::open_in_memory().unwrap();
        let input = [
            request(Some("E_GUARD")),
            request(Some("E_FUTURE_UNKNOWN")),
            request(None),
        ]
        .join("\n");
        publish(&mut db, &input).unwrap();
        let h = history(&db, None, None).unwrap();
        assert_eq!(h["history"][0]["inspection"]["outcome"], "accepted");
        assert_eq!(
            h["history"][1]["inspection"]["catalog"]["status"],
            "unregistered"
        );
        assert_eq!(
            h["history"][2]["inspection"]["catalog"]["reported"],
            "E_GUARD"
        );
        assert_eq!(
            history(&db, Some("E_JAVA_GUARD"), None).unwrap()["history"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(h["history"][2]["inspection"]["can_apply_fixes"], false);
    }
    #[test]
    fn rollback_and_database_isolation() {
        let mut db = Connection::open_in_memory().unwrap();
        let ok = request(Some("E_MOVED"));
        publish(&mut db, &ok).unwrap();
        for bad in [
            ok.replace("\"source\":\"x\"", "\"source\":\"y\""),
            ok.replace("\"source\":", "\"source\":\"x\",\"source\":"),
        ] {
            assert!(publish(&mut db, &format!("{ok}\n{bad}")).is_err());
        }
        assert_eq!(
            history(&db, None, None).unwrap()["history"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let mut unrelated = Connection::open_in_memory().unwrap();
        unrelated
            .execute_batch("CREATE TABLE units(id INTEGER)")
            .unwrap();
        assert!(publish(&mut unrelated, &ok).is_err());
        assert!(history(&unrelated, None, None).is_err());
    }

    #[test]
    fn multiple_codes_one_report() {
        let mut db = Connection::open_in_memory().unwrap();
        let mut q: Value = serde_json::from_str(&request(Some("E_GUARD"))).unwrap();
        q["report"]["schema"] = json!("atto-compiler-diagnostics-v3");
        let mut warning = q["report"]["diagnostics"][0].clone();
        warning["code"] = json!("W_REDUNDANT_VAL_MUT");
        warning["severity"] = json!("warning");
        let items = q["report"]["diagnostics"].as_array_mut().unwrap();
        items.push(warning.clone());
        items.push(warning.clone());
        assert!(agent_diagnostics::inspect(&q).is_err());
        publish(&mut db, &q.to_string()).unwrap();
        for key in ["E_JAVA_GUARD", "W_REDUNDANT_VAL_MUT"] {
            let h = history(&db, Some(key), None).unwrap();
            assert_eq!(h["history"].as_array().unwrap().len(), 1);
            assert_eq!(
                h["history"][0]["inspection"]["catalog_entries"]
                    .as_array()
                    .unwrap()
                    .len(),
                3
            );
        }
        q["report"]["outcome"] = json!("accepted");
        assert!(publish(&mut db, &q.to_string()).is_err());
        q["report"]["diagnostics"] = json!([warning]);
        publish(&mut db, &q.to_string()).unwrap();
        q["report"]["diagnostics"][0]["severity"] = json!("note");
        assert!(publish(&mut db, &q.to_string()).is_err());
        q["report"]["diagnostics"] = json!(vec![warning; 129]);
        assert!(publish(&mut db, &q.to_string()).is_err());
    }

    #[test]
    fn strict_audit_and_target_filter() {
        let mut db = Connection::open_in_memory().unwrap();
        let known = request(Some("E_MOVED"));
        assert_eq!(
            ingest(&mut db, &known, true).unwrap()["diagnostics_checked"],
            1
        );
        for code in [
            None,
            Some("E_UNKNOWN_ABC"),
            Some("E_RS_UNBOUND"),
            Some("W_REDUNDANT_VAL_MUT"),
        ] {
            assert!(ingest(&mut db, &request(code), true).is_err());
        }
        let mut rust: Value = serde_json::from_str(&request(Some("E_UNBOUND"))).unwrap();
        for key in ["expected", "report"] {
            rust[key]["backend"] = json!("wasm");
            rust[key]["compiler"] = json!("atto-source.rs");
        }
        let input = format!("{}\n{}", known, rust);
        assert_eq!(ingest(&mut db, &input, true).unwrap()["reports_checked"], 2);
        publish(&mut db, &input).unwrap();
        assert_eq!(
            history(&db, Some("E_RS_UNBOUND"), Some("wasm")).unwrap()["history"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            history(&db, None, Some("java")).unwrap()["history"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            history(&db, Some("E_MOVED"), Some("wasm")).unwrap()["history"],
            json!([])
        );
    }
}
