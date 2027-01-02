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
