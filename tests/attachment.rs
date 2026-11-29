use atto_index::store::Store;
#[test]
fn attachment_denies_invalid_alias_and_writes() {
    let root = std::env::temp_dir().join(format!("atto-index-attach-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let a = root.join("static.sqlite");
    let b = root.join("runtime?name.sqlite");
    let writer = Store::open(&a).unwrap();
    drop(writer);
    let runtime = rusqlite::Connection::open(&b).unwrap();
    runtime
        .execute_batch("CREATE TABLE evidence(n INTEGER); INSERT INTO evidence VALUES(42);")
        .unwrap();
    drop(runtime);
    let store = Store::open_readonly(&a).unwrap();
    assert!(store.attach_readonly("x; DROP TABLE units", &b).is_err());
    assert!(store.attach_readonly("main", &b).is_err());
    assert!(store
        .attach_readonly("missing", &root.join("missing.sqlite"))
        .is_err());
    store.attach_readonly("runtime", &b).unwrap();
    let n: i64 = store
        .conn
        .query_row("SELECT n FROM runtime.evidence", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 42);
    assert!(store
        .conn
        .execute("DELETE FROM runtime.evidence", [])
        .is_err());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
