//! Invariants exercised through publication and the same MCP leaf used by editors.
use crate::{diagnostic_scope::Scope, diagnostics, facts, ingest, mcp, package_scopes::Map,
    store::Store, update::hex_sha256};
use serde_json::{json, Value};

fn prepared(path: &str, code: &str) -> ingest::PreparedUnit {
    let source = format!("// {code}\n");
    let header = json!({"kind":"unit","schema":facts::SCHEMA,"unit":path,
        "source_sha256":hex_sha256(source.as_bytes()),"compiler":"atto-source.rs",
        "compiler_version":"test","outcome":"accepted","lines":1});
    let function = json!({"kind":"function","id":"fn:f","qname":"f","line":1,"end_line":1,
        "col":1,"coverage":"full","gaps":[],"ret":"void","suspends":false,
        "diagnostic_index_v1":{"fingerprints":{},"sites":[
            {"line":1,"col":1,"code":code,"relation":"emits"},
            {"line":1,"col":2,"code":"E_SHARED","relation":"handles"}]}});
    let unit = facts::parse(&format!("{header}\n{function}\n")).unwrap();
    ingest::PreparedUnit { unit, size:source.len() as i64, source, mtime_ns:1 }
}

fn query(s: &Store, args: Value) -> Value {
    mcp::call_tool(s, None, diagnostics::TOOL, &args).unwrap()
}

#[test]
fn namespace_moves_and_republication_reconcile_both_directions() {
    let mut s = Store::open_memory().unwrap();
    let mut scopes = Map::new();
    for (file,ns) in [("a.atto","alpha"),("b.atto","beta")] {
        scopes.insert(file.into(),Scope{package:"example@1".into(),namespace:ns.into()});
    }
    let base = s.generation().unwrap();
    let (_,_,g,_) = ingest::refresh_with_exports(&mut s,base,
        &[prepared("a.atto","E_OLD"),prepared("b.atto","E_OTHER")],&[],Some("test"),&scopes).unwrap();
    let page = query(&s,json!({"code":"E_SHARED","limit":1}));
    assert_eq!(page["next_offset"],1);
    assert_eq!(page["generation"],g);
    scopes.get_mut("a.atto").unwrap().namespace = "gamma".into();
    let (_,_,next,impact) = ingest::refresh_with_exports(&mut s,g,&[],&[],Some("test"),&scopes).unwrap();
    assert_eq!(next,g+1);
    assert_eq!(impact["scope_count"],2);
    assert!(mcp::call_tool(&s,None,diagnostics::TOOL,
        &json!({"code":"E_SHARED","generation":g,"offset":1})).is_err());
    let scoped = |ns:&str| json!({"code":"E_SHARED","package":"example@1","namespace":ns});
    assert_eq!(query(&s,scoped("alpha"))["items"],json!([]));
    assert_eq!(query(&s,scoped("gamma"))["items"][0]["unit"],"a.atto");
    let (_,_,g,_) = ingest::refresh_with_exports(&mut s,next,
        &[prepared("a.atto","E_NEW")],&[],Some("test"),&scopes).unwrap();
    assert_eq!(query(&s,json!({"code":"E_OLD"}))["items"],json!([]));
    let line = query(&s,json!({"unit":"a.atto","line":1}));
    let reverse = query(&s,json!({"code":"E_NEW"}));
    assert_eq!(line["items"][0],reverse["items"][0]);
    assert_eq!(reverse["items"][0]["basis"],"compiler_site");
    // Simulate a projection lost independently of an intact input receipt.
    s.conn.execute("DELETE FROM diagnostic_sites WHERE code='E_NEW'",[]).unwrap();
    let (_,_,repaired,_) = ingest::refresh_with_exports(&mut s,g,
        &[prepared("a.atto","E_NEW")],&[],Some("test"),&scopes).unwrap();
    assert_eq!(repaired,g+1);
    assert_eq!(query(&s,json!({"code":"E_NEW"}))["items"],reverse["items"]);
    scopes.remove("a.atto");
    ingest::refresh_with_exports(&mut s,repaired,&[],&["a.atto".into()],Some("test"),&scopes).unwrap();
    assert_eq!(query(&s,scoped("gamma"))["items"],json!([]));
    assert_eq!(query(&s,scoped("beta"))["items"][0]["unit"],"b.atto");
}

#[test]
fn malformed_batch_and_stale_writer_cannot_publish() {
    let mut s = Store::open_memory().unwrap();
    let g = s.generation().unwrap();
    let mut bad = prepared("bad.atto","E_BAD");
    bad.unit.records[0]["diagnostic_index_v1"]["sites"][0]["line"] = json!(2);
    assert!(ingest::apply_refresh(&mut s,g,&[prepared("a.atto","E_A"),bad],&[]).is_err());
    assert_eq!(s.generation().unwrap(),g);
    assert!(s.unit_inventory().unwrap().is_empty());
    ingest::apply_refresh(&mut s,g,&[prepared("a.atto","E_A")],&[]).unwrap();
    assert!(ingest::apply_refresh(&mut s,g,&[],&["a.atto".into()]).is_err());
    assert_eq!(query(&s,json!({"code":"E_A"}))["items"][0]["unit"],"a.atto");
}

#[test]
fn wal_publication_and_abrupt_writer_exit() {
    const CHILD: &str = "ATTO_INDEX_TEST_WAL_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        let s = Store::open(std::path::Path::new(&path)).unwrap();
        s.conn.execute_batch("PRAGMA cache_size=2; BEGIN IMMEDIATE;
            DELETE FROM units; UPDATE meta SET value='999' WHERE key='generation';
            CREATE TABLE interrupted(x); INSERT INTO interrupted VALUES(zeroblob(1048576));").unwrap();
        // Skip destructors, including the SQLite connection's rollback.
        std::process::exit(73);
    }
    let dir = std::env::temp_dir().join(format!("index-publication-{}-{}",
        std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let mut writer = Store::open(&path).unwrap();
    let base = writer.generation().unwrap();
    ingest::apply_refresh(&mut writer,base,&[prepared("a.atto","E_BEFORE")],&[]).unwrap();
    let reader = Store::open_readonly(&path).unwrap();
    reader.read_snapshot(|s| {
        assert_eq!(s.generation()?,base+1);
        ingest::apply_refresh(&mut writer,base+1,&[prepared("a.atto","E_AFTER")],&[])?;
        assert_eq!(s.generation()?,base+1);
        assert_eq!(s.conn.query_row("SELECT COUNT(*) FROM diagnostic_sites WHERE code='E_BEFORE'",
            [],|r|r.get::<_,i64>(0)).unwrap(),1);
        Ok(())
    }).unwrap();
    assert_eq!(reader.generation().unwrap(),base+2);
    drop(reader);
    drop(writer);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","publication_tests::wal_publication_and_abrupt_writer_exit"])
        .env(CHILD,&path).status().unwrap();
    assert_eq!(status.code(),Some(73));
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.generation().unwrap(),base+2);
    assert_eq!(query(&reopened,json!({"code":"E_AFTER"}))["items"][0]["unit"],"a.atto");
    assert_eq!(reopened.conn.query_row("PRAGMA integrity_check",[],|r|r.get::<_,String>(0)).unwrap(),"ok");
    drop(reopened);
    std::fs::remove_dir_all(dir).unwrap();
}
