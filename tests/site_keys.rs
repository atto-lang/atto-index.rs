use atto_index::{facts, ingest, store::Store};
use serde_json::Value;
fn keyed() -> String {
    let mut i = 0;
    include_str!("fixtures/pay.jsonl")
        .lines()
        .map(|line| {
            let mut v: Value = serde_json::from_str(line).unwrap();
            if v["kind"] == "site" {
                v["id"] = Value::String(format!("{}/site/{i}", v["fn"].as_str().unwrap()));
                i += 1;
            }
            v.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
#[test]
fn explicit_keys_ingest_and_duplicates_fail() {
    let input = keyed();
    let u = facts::parse(&input).unwrap();
    let mut db = Store::open_memory().unwrap();
    ingest::replace_unit(&mut db, &u, None, 0, 0).unwrap();
    let n: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM site_keys", [], |r| r.get(0))
        .unwrap();
    assert!(n > 0);
    let one = input
        .lines()
        .find(|l| l.contains("\"kind\":\"site\""))
        .unwrap();
    assert!(facts::parse(&format!("{input}\n{one}")).is_err());
    let bad = one.replace("/site/", "/foreign/");
    assert!(facts::parse(&input.replacen(one, &bad, 1)).is_err());
    let mut legacy = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
    // A different exporter revision is required to change the fact schema/profile.
    legacy.compiler_version.push_str("-legacy");
    ingest::replace_unit(&mut db, &legacy, None, 0, 0).unwrap();
    let n: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM site_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}
