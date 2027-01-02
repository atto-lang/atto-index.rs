use atto_index::{scalar_impact::plan, update::hex_sha256};
use serde_json::{json, Value};

fn declaration(arity: usize, link: &str) -> Value {
    json!({"semantic_sha256":"a".repeat(64),"abi_sha256":"b".repeat(64),"symbol":link,
 "contract":{"parameters":vec!["checked-i64-by-value";arity],"result":"checked-i64-by-value","execution":"synchronous","blocking":false,"heap":false,"may_trap":true,"borrows":false,"callbacks":false}})
}
fn report() -> Value {
    json!({"schema":"atto-scalar-declarations-v1","provider":"zed","package":"@acme.demo.math","module":"math","target":"linux","exports":{"a":declaration(1,"a"),"b":declaration(0,"b")}})
}
fn callers(old: &str) -> Value {
    json!({"schema":"atto-scalar-callers-v1","before_sha256":hex_sha256(old.as_bytes()),"callers":{"first":["a"],"second":["b"],"both":["a","b"]}})
}
#[test]
fn checks_are_distinct_from_object_invalidation() {
    let before = report().to_string();
    let apply = |v: Value| plan(&before, &v.to_string(), &callers(&before).to_string()).unwrap();
    let mut v = report();
    v["exports"]["extra"] = declaration(0, "extra");
    assert_eq!(apply(v.clone())["recompile"], json!([]));
    v["exports"]["a"]["abi_sha256"] = json!("c".repeat(64));
    let result = apply(v.clone());
    assert_eq!(result["recheck"], json!([]));
    assert_eq!(result["recompile"], json!(["both", "first"]));
    v["exports"]["a"] = declaration(2, "a2");
    assert_eq!(apply(v.clone())["recheck"], json!(["both", "first"]));
    v["exports"].as_object_mut().unwrap().remove("b");
    assert_eq!(apply(v)["recheck"], json!(["both", "first", "second"]));
}
#[test]
fn rejects_stale_unknown_or_ambiguous_edges() {
    let before = report().to_string();
    let mut edges = callers(&before);
    for bad in [json!(["a", "a"]), json!(["missing"]), json!([])] {
        edges["callers"]["first"] = bad;
        assert!(plan(&before, &before, &edges.to_string()).is_err());
    }
    let edges = callers(&before).to_string();
    assert!(plan(&format!("{before}\n"), &before, &edges).is_err());
    assert!(plan(
        &before,
        &before,
        &edges.replace("\"first\":", "\"first\":[\"b\"],\"first\":")
    )
    .is_err());
    let mut changed = report();
    changed["provider"] = json!("other");
    assert!(plan(&before, &changed.to_string(), &edges).is_err());
    let mut changed = report();
    changed["exports"]["b"]["contract"]["execution"] = json!("suspending");
    assert!(plan(&before, &changed.to_string(), &edges).is_err());
}

#[test]
fn snapshots_bind_the_caller_inventory_and_reject_corruption() {
    use atto_index::scalar_impact::run;
    use std::fs;
    let root = std::env::temp_dir().join(format!(
        "atto-scalar-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let path = |name: &str| root.join(name).to_str().unwrap().to_owned();
    let before = report().to_string();
    let mut edges = callers(&before);
    fs::write(path("old"), &before).unwrap();
    let save = || run(&["--save".into(), path("db"), path("old"), path("edges")]);
    fs::write(path("edges"), "{}").unwrap();
    assert!(save().is_err());
    assert!(!root.join("db").exists());
    fs::write(path("edges"), edges.to_string()).unwrap();
    let first = save().unwrap();
    assert_eq!(save().unwrap(), first);
    edges["callers"].as_object_mut().unwrap().remove("first");
    fs::write(path("edges"), edges.to_string()).unwrap();
    let second = save().unwrap();
    assert_ne!(first, second);
    let mut after = report();
    after["exports"].as_object_mut().unwrap().remove("a");
    fs::write(path("after"), after.to_string()).unwrap();
    let load = |v: &Value| {
        run(&[
            "--from".into(),
            path("db"),
            v["snapshot"].as_str().unwrap().into(),
            path("after"),
        ])
    };
    assert_eq!(load(&first).unwrap()["recheck"], json!(["both", "first"]));
    assert_eq!(load(&second).unwrap()["recheck"], json!(["both"]));
    rusqlite::Connection::open(path("db"))
        .unwrap()
        .execute(
            "UPDATE scalar_snapshots_v1 SET callers=?1",
            [edges.to_string()],
        )
        .unwrap();
    assert!(load(&first).unwrap_err().contains("digest mismatch"));
    assert!(save().is_ok());
    fs::remove_dir_all(root).unwrap();
}

fn build_receipt() -> Value {
    let p = "a".repeat(64);
    let h = "c".repeat(64);
    json!({"schema":"atto-scalar-build-v1","compiler_sha256":h,"program_sha256":h,"units":{
        "zed:@acme.demo.math:math":{"action":"external","pin":p,"object_sha256":h,
        "input_sha256":null,"source_sha256":null,"declarations":report(),"requires":[],"calls":null},
        "app":{"action":"compiled","pin":null,"object_sha256":h,"source_sha256":h,"input_sha256":h,"declarations":null,
        "requires":[p],"calls":{"zed:@acme.demo.math:math":["a"]}}
    }})
}

#[test]
fn complete_build_graph_validates_before_persistence_and_rechecks_only_consumed_members() {
    use atto_index::scalar_impact::run;
    use std::fs;
    let root = std::env::temp_dir().join(format!(
        "atto-graph-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let path = |name: &str| root.join(name).to_str().unwrap().to_owned();
    let old = build_receipt();
    let provider = "zed:@acme.demo.math:math";
    fs::write(path("old"), old.to_string()).unwrap();
    let save = || run(&["--save-graph".into(), path("db"), path("old")]);
    let id = hex_sha256(old.to_string().as_bytes());
    assert_eq!(save().unwrap()["snapshot"], id);
    let load = |next: &Value| {
        fs::write(path("new"), next.to_string()).unwrap();
        run(&["--from-graph".into(), path("db"), id.clone(), path("new")])
    };
    assert_eq!(load(&old).unwrap()["relink"], false);
    let mut next = old.clone();
    next["units"][provider]["pin"] = json!("b".repeat(64));
    assert!(load(&next).is_err());
    next["units"]["app"]["requires"] = json!(["b".repeat(64)]);
    next["units"][provider]["declarations"]["exports"]["b"] = declaration(2, "changed");
    let result = load(&next).unwrap();
    assert_eq!(result["refresh_pins"], json!(["app"]));
    assert_eq!(result["recompile"], json!([]));
    assert_eq!(result["relink"], true);
    next["units"][provider]["declarations"]["exports"]["a"]["symbol"] = json!("other");
    let result = load(&next).unwrap();
    assert_eq!(result["recheck"], json!([]));
    assert_eq!(result["recompile"], json!(["app"]));
    next["units"][provider]["declarations"]["exports"]["a"] = declaration(0, "zero");
    assert_eq!(load(&next).unwrap()["recheck"], json!(["app"]));
    for uses in [json!(["a", "a"]), json!(["missing"]), json!([])] {
        let mut bad = old.clone();
        bad["units"]["app"]["calls"][provider] = uses;
        assert!(load(&bad).is_err());
    }
    let mut bad = old.clone();
    bad["units"][provider]["requires"] = json!(["a".repeat(64)]);
    assert!(load(&bad).is_err());
    let mut bad = old.clone();
    bad["units"]["app"]["requires"] = json!([]);
    bad["units"]["app"]["calls"] = json!({});
    assert!(load(&bad).is_err());
    let mut bad = old.clone();
    bad["units"][provider]["declarations"]["module"] = json!("evil");
    assert!(load(&bad).is_err());
    rusqlite::Connection::open(path("db"))
        .unwrap()
        .execute("UPDATE scalar_builds_v1 SET receipt=?1", [next.to_string()])
        .unwrap();
    assert!(load(&old).unwrap_err().contains("digest mismatch"));
    assert!(save().is_err());
    fs::remove_dir_all(root).unwrap();
}
