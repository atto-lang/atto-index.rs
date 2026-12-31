//! The operational question layer end to end: built with the facts, kept in
//! step by updates, answered through the same tool calls MCP clients use.

use atto_index::facts::parse;
use atto_index::ingest::{apply_refresh, replace_unit, PreparedUnit};
use atto_index::questions::QUESTIONS;
use atto_index::signals;
use atto_index::store::Store;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const APP: &str = r#"fnc fetch(String url): int {
  val body = http.get(url);
  if body == 0 {
    throw Error("fetch failed for " + url);
  }
  return body;
}
fnc main(): int {
  val host = env.get("API_HOST");
  try {
    fetch(host);
  } catch (e) { }
  otel.log("svc", "", "", "ERROR", "giving up after " + tries + " tries, token " + auth_token);
  return 0;
}
"#;

/// Facts the compiler would emit for `APP`: two functions and one call.
fn unit(path: &str, source: &str, accepted: bool) -> PreparedUnit {
    let sha = format!("{:x}", Sha256::digest(source.as_bytes()));
    let mut wire = vec![json!({"kind":"unit","schema":"atto-index-facts-v1","unit":path,"source_sha256":sha,
        "compiler":"atto-source.rs","compiler_version":"0.2.0","compiler_git_sha":null,
        "outcome": if accepted {"accepted"} else {"rejected"},
        "diagnostic": if accepted {Value::Null} else {json!({"code":"E_SYNTAX","message":"x","line":1,"col":1})},
        "precision":"start-pos","lines":source.lines().count()})];
    if accepted {
        for (id, name, arity, line, end) in [("fetch/1", "fetch", 1, 1, 6), ("main/0", "main", 0, 8, 14)] {
            wire.push(json!({"kind":"function","id":id,"qname":name,"arity":arity,"owner":"top","ret":"int",
                "suspends":false,"line":line,"col":5,"end_line":end,"coverage":"full","gaps":[],"rejected":null}));
        }
        wire.push(json!({"kind":"call","fn":"main/0","callee":"fetch/1","call_kind":"direct","certainty":"exact",
            "line":11,"col":5,"guard":null,"args":[]}));
    }
    let text: String = wire.iter().map(|v| format!("{v}\n")).collect();
    PreparedUnit { unit: parse(&text).unwrap(), source: source.into(), size: source.len() as i64, mtime_ns: 0 }
}

fn store(units: &[PreparedUnit]) -> Store {
    let mut s = Store::open_memory().unwrap();
    apply_refresh(&mut s, 0, units, &[]).unwrap();
    s
}

fn ask(s: &Store, question: &str, target: Option<&str>) -> Value {
    let mut args = json!({"question": question});
    if let Some(t) = target {
        args["target"] = json!(t);
    }
    atto_index::mcp::call_tool(s, None, "atto_index_answer", &args).unwrap()
}

#[test]
fn forty_ranked_questions_all_run() {
    let s = store(&[unit("src/app.atto", APP, true)]);
    assert_eq!(QUESTIONS.len(), 40);
    let ids: std::collections::BTreeSet<_> = QUESTIONS.iter().map(|q| q.id).collect();
    assert_eq!(ids.len(), 40);
    for q in QUESTIONS {
        let target = match q.id {
            "which-log" => Some("fetch failed for x"),
            "value-origin" | "references" => Some("fetch"),
            _ if q.needs_target() => Some("fetch"),
            _ => None,
        };
        let a = ask(&s, q.id, target);
        assert_eq!(a["id"], q.id);
        assert_eq!(a["complete_coverage"], true, "{}", q.id);
    }
    // The document is the public list, so it must name every question.
    let doc = include_str!("../docs/OPERATIONAL_QUESTIONS_V1.md");
    for q in QUESTIONS {
        assert!(doc.contains(&format!("`{}`", q.id)), "{} is undocumented", q.id);
        assert!(doc.contains(q.text), "{} text differs", q.id);
    }
}

#[test]
fn answers_point_at_the_right_lines() {
    let s = store(&[unit("src/app.atto", APP, true)]);
    let first = |q: &str, t: Option<&str>| ask(&s, q, t)["result"]["rows"][0].clone();
    let hit = first("which-log", Some("2026-12-31 fetch failed for https://a.example"));
    assert_eq!((&hit["line"], &hit["function"], &hit["match"]), (&json!(4), &json!("fetch"), &json!("part_of_line")));
    let hit = first("which-log", Some("giving up after 3 tries, token abc"));
    assert_eq!((&hit["line"], &hit["match"], &hit["severity"]), (&json!(13), &json!("whole_message"), &json!(17)));
    let swallowed = first("swallowed-errors", None);
    assert_eq!((&swallowed["line"], &swallowed["disposition"]), (&json!(12), &json!("empty")));
    assert_eq!(first("missing-timeouts", None)["line"], 2);
    assert_eq!(first("sensitive-logs", None)["sensitive"], json!(["auth_token"]));
    let config = first("config", None);
    assert_eq!((&config["setting"], &config["has_default"]), (&json!("API_HOST"), &json!(0)));
    // main raises nothing itself; the error comes from the function it calls.
    let raised = ask(&s, "errors-raised", Some("main"));
    assert_eq!(raised["result"]["rows"][0]["depth"], 1);
    assert_eq!(raised["result"]["rows"][0]["line"], 4);
    assert_eq!(first("who-catches", Some("fetch"))["disposition"], "empty");
    // A target narrows by function, file or directory.
    for (target, n) in [("fetch", 1), ("main", 0), ("src", 1), ("src/", 1), ("src/app.atto", 1)] {
        assert_eq!(ask(&s, "dependencies", Some(target))["result"]["total"], n, "{target}");
    }
}

#[test]
fn rejected_files_are_still_read_and_gaps_are_reported() {
    let s = store(&[unit("src/app.atto", APP, false)]);
    let a = ask(&s, "swallowed-errors", None);
    assert_eq!((&a["finding"], &a["complete_coverage"]), (&json!("found"), &json!(true)));
    let a = ask(&s, "errors-raised", Some("fetch"));
    assert_eq!(a["result"]["scope"], "matched_by_name");
    assert_eq!(a["result"]["total"], 1);
    // Without compiler facts, calls are matched by name and labelled.
    assert_eq!(ask(&s, "errors-raised", Some("main"))["result"]["rows"][0]["depth"], 1);
    assert_eq!(ask(&s, "who-catches", Some("fetch"))["result"]["total"], 1);
    assert_eq!(ask(&s, "dead-code", None)["finding"], "none_found");
    let a = ask(&s, "callers", Some("fetch"));
    assert_eq!((&a["result"]["scope"], &a["complete_coverage"]), (&json!("matched_by_name"), &json!(false)));
    assert_eq!(a["result"]["calls_matched_by_name"][0]["line"], 11);
    assert_eq!(ask(&s, "effects", Some("fetch"))["result"]["definitions"][0]["line"], 1);
    // A file ingested without its source cannot be scanned.
    let mut s = Store::open_memory().unwrap();
    replace_unit(&mut s, &unit("src/app.atto", APP, true).unit, None, 0, 0).unwrap();
    assert_eq!(ask(&s, "logs", None)["finding"], "unknown");
}

#[test]
fn updates_removals_and_backfill_leave_no_stale_rows() {
    let mut s = store(&[unit("src/app.atto", APP, true)]);
    let rows = |s: &Store| -> Vec<(String, i64)> {
        let mut st = s.conn.prepare("SELECT kind,line FROM op_sites_v1 ORDER BY line,col,kind").unwrap();
        let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect();
        r
    };
    let before = rows(&s);
    assert!(!before.is_empty());
    // A changed file must equal a from-scratch build of the same text.
    let edited = APP.replace("catch (e) { }", "catch (e) { throw e; }");
    let g = s.generation().unwrap();
    apply_refresh(&mut s, g, &[unit("src/app.atto", &edited, true)], &[]).unwrap();
    assert_eq!(rows(&s), rows(&store(&[unit("src/app.atto", &edited, true)])));
    assert_eq!(ask(&s, "swallowed-errors", None)["finding"], "none_found");
    // An index from before this layer is filled in without a new generation.
    let g = s.generation().unwrap();
    s.conn.execute_batch("DELETE FROM op_scans_v1; DELETE FROM op_sites_v1; DELETE FROM op_functions_v1; DELETE FROM op_calls_v1;").unwrap();
    assert_eq!(ask(&s, "swallowed-errors", None)["finding"], "unknown");
    assert_eq!(signals::backfill(&mut s).unwrap(), 1);
    assert_eq!(signals::backfill(&mut s).unwrap(), 0);
    assert_eq!(s.generation().unwrap(), g);
    assert_eq!(rows(&s), rows(&store(&[unit("src/app.atto", &edited, true)])));
    apply_refresh(&mut s, g, &[], &["src/app.atto".into()]).unwrap();
    assert!(rows(&s).is_empty());
}

#[test]
fn bad_requests_are_refused() {
    let s = store(&[unit("src/app.atto", APP, true)]);
    let call = |tool: &str, args: Value| atto_index::mcp::call_tool(&s, None, tool, &args);
    assert!(call("atto_index_answer", json!({"question": "nope"})).is_err());
    assert!(call("atto_index_answer", json!({"question": "callers"})).is_err());
    for typo in ["sr", "fetchh", "src/ap"] {
        assert!(call("atto_index_answer", json!({"question": "logs", "target": typo})).is_err(), "{typo}");
    }
    assert!(call("atto_index_questions", json!({"audience": "cats"})).is_err());
    assert!(call("atto_index_match_log", json!({"message": " "})).is_err());
    assert_eq!(call("atto_index_questions", json!({})).unwrap()["total"], 40);
    let aql = call("execute_aql", json!({"query": "call atto_index_answer\nquestion = \"logs\""})).unwrap();
    assert_eq!(aql["id"], "logs");
}

#[test]
fn a_suspension_mark_or_a_credential_does_not_spoil_answers() {
    let source = "pub ∂ fnc main(): int {\n  http.get(\"https://user:hunter2pw@db.example/x\");\n  http.get(\"https://a.example?api_key=hunter2\");\n  return 0;\n}\n// ends in ∂";
    let s = store(&[unit("src/main.atto", source, false), unit("src/end.atto", "fnc f(): void { } ∂", false)]);
    let entry = ask(&s, "entry-points", None);
    assert_eq!((&entry["finding"], &entry["result"]["rows"][0]["function"]), (&json!("found"), &json!("main")));
    for question in ["dependencies", "hard-coded-endpoints", "missing-timeouts"] {
        let answer = ask(&s, question, None);
        assert_eq!(answer["finding"], "found", "{question}");
        assert!(!answer.to_string().contains("hunter2"), "{answer}");
    }
    assert!(ask(&s, "dependencies", None).to_string().contains("https://db.example/x"));
}
