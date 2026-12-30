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
const ID: i64 = 0x41544431;
fn publish(db: &mut Connection, input: &str) -> Result<Value> {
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
            let found = lookup(code, Some(&backend));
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
        if report["diagnostic_schema"] == "atto-compiler-diagnostics-v3" {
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
    tx.commit().map_err(err)?;
    Ok(json!({"reports_added":count,"producer_authenticated":false}))
}
fn history(db: &Connection, filter: Option<&str>) -> Result<Value> {
    if db
        .query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))
        .map_err(err)?
        != ID
    {
        return Err("wrong database".into());
    }
    let indexed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='diagnostic_codes')",[],|r|r.get(0)).map_err(err)?;
    let sql=match (filter,indexed){
        (None,_)=>"SELECT id,report FROM reports WHERE ?1 IS NULL ORDER BY id DESC LIMIT 101",
        (Some(_),false)=>"SELECT id,report FROM reports WHERE code=?1 ORDER BY id DESC LIMIT 101",
        (Some(_),true)=>"SELECT id,report FROM reports WHERE id IN
            (SELECT id FROM reports WHERE code=?1 UNION SELECT report_id FROM diagnostic_codes WHERE code=?1)
            ORDER BY id DESC LIMIT 101"
    };
    let mut q = db.prepare(sql).map_err(err)?;
    let mut rows = q.query([filter]).map_err(err)?;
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
    match args.first().map(String::as_str){
 Some("list") if args.len()==1=>Ok(bank().clone()),
 Some("explain") if matches!(args.len(),2|3)=>Ok(lookup(&args[1],args.get(2).map(String::as_str))),
 Some("import") if args.len()==2=>{
 let mut s=String::new();
 std::io::stdin().lock().take(4194305).read_to_string(&mut s).map_err(err)?;
 publish(&mut Connection::open(&args[1]).map_err(err)?,&s)
 }
 Some("history") if matches!(args.len(),2|3)=>history(&Connection::open_with_flags(&args[1],OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?,args.get(2).map(String::as_str)),
 _=>Err("diagnostics list | explain CODE [BACKEND] | import DB < requests.jsonl | history DB [CODE]".into())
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
            "d039af4eb8ed2a09554319c18fcc22d77c00f321968aa4bcda5413cb6ce475a4"
        );
        for (k, v) in bank()["definitions"].as_object().unwrap() {
            let owner = v["owner"].as_str().unwrap();
            assert_eq!(&lookup(k, Some(owner))["definition"], v);
            if let Some(old) = v["legacy"].as_str() {
                assert_eq!(&lookup(old, Some(owner))["definition"], v);
            }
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
        let h = history(&db, None).unwrap();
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
            history(&db, Some("E_JAVA_GUARD")).unwrap()["history"]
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
            history(&db, None).unwrap()["history"]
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
        assert!(history(&unrelated, None).is_err());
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
            let h = history(&db, Some(key)).unwrap();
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
}
