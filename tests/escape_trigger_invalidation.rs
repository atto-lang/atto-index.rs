use rusqlite::Connection;

fn fixture() -> Connection {
    let db=Connection::open_in_memory().unwrap();
    db.execute_batch(r#"
        CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
        CREATE TABLE dep_snapshot_v1(id INTEGER PRIMARY KEY);
        CREATE TABLE dep_declaration_v1(id INTEGER PRIMARY KEY);
        CREATE TABLE dep_consumed_v1(id INTEGER PRIMARY KEY);
        CREATE TABLE units(
            id INTEGER PRIMARY KEY,path TEXT NOT NULL,sha256 TEXT NOT NULL,
            compiler TEXT NOT NULL,compiler_version TEXT NOT NULL,
            compiler_git_sha TEXT,schema TEXT NOT NULL,outcome TEXT NOT NULL,
            source TEXT,generation INTEGER NOT NULL,size INTEGER,mtime INTEGER
        );
        CREATE TABLE unit_fact_receipts(unit_id INTEGER PRIMARY KEY,fact_sha256 TEXT NOT NULL);
        INSERT INTO meta VALUES('generation','1');
        INSERT INTO meta VALUES('refresh_identity_v1','identity-1');
        INSERT INTO dep_snapshot_v1 VALUES(1);
        INSERT INTO dep_declaration_v1 VALUES(1);
        INSERT INTO dep_consumed_v1 VALUES(1);
        INSERT INTO units VALUES(1,'unit.atto','source-sha','compiler','version',NULL,
            'facts-v1','accepted','source',1,100,200);
        INSERT INTO unit_fact_receipts VALUES(1,'fact-sha');
    "#).unwrap();
    db.execute_batch(include_str!("../schema/escape_sidecar_v1.sql")).unwrap();
    db
}

fn assert_invalidated(before: &str, mutation: &str) {
    let db=fixture();
    if !before.is_empty(){db.execute_batch(before).unwrap();}
    db.execute("INSERT INTO escape_sidecar_v1(owner,generation,payload) VALUES('fn',1,'{}')",[]).unwrap();
    db.execute_batch(mutation).unwrap();
    let count:i64=db.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    assert_eq!(count,0,"mutation should invalidate the escape sidecar: {mutation}");
}

#[test]
fn every_identity_trigger_reclaims_escape_sidecars() {
    let cases=[
        ("","UPDATE meta SET value='2' WHERE key='generation'","generation update"),
        ("","UPDATE meta SET value='identity-2' WHERE key='refresh_identity_v1'","refresh identity update"),
        ("","INSERT INTO dep_snapshot_v1 VALUES(2)","dependency snapshot insert"),
        ("","UPDATE dep_snapshot_v1 SET id=2 WHERE id=1","dependency snapshot update"),
        ("","DELETE FROM dep_snapshot_v1 WHERE id=1","dependency snapshot delete"),
        ("","INSERT INTO dep_declaration_v1 VALUES(2)","dependency declaration insert"),
        ("","UPDATE dep_declaration_v1 SET id=2 WHERE id=1","dependency declaration update"),
        ("","DELETE FROM dep_declaration_v1 WHERE id=1","dependency declaration delete"),
        ("","INSERT INTO dep_consumed_v1 VALUES(2)","dependency consumed insert"),
        ("","UPDATE dep_consumed_v1 SET id=2 WHERE id=1","dependency consumed update"),
        ("","DELETE FROM dep_consumed_v1 WHERE id=1","dependency consumed delete"),
        ("DELETE FROM meta WHERE key='refresh_identity_v1';","INSERT INTO meta VALUES('refresh_identity_v1','identity-2')","refresh identity insert"),
        ("","DELETE FROM meta WHERE key='refresh_identity_v1'","refresh identity delete"),
        ("DELETE FROM meta WHERE key='generation';","INSERT INTO meta VALUES('generation','2')","generation insert"),
        ("","DELETE FROM meta WHERE key='generation'","generation delete"),
        ("","UPDATE meta SET key='generation-renamed' WHERE key='generation'","generation key rename"),
        ("","INSERT INTO units VALUES(2,'unit2.atto','sha2','compiler','version',NULL,'facts-v1','accepted','source',1,10,20)","unit insert"),
        ("","DELETE FROM units WHERE id=1","unit delete"),
        ("","UPDATE units SET sha256='changed' WHERE id=1","unit source identity update"),
        ("","INSERT INTO unit_fact_receipts VALUES(2,'fact2')","fact receipt insert"),
        ("","UPDATE unit_fact_receipts SET fact_sha256='changed' WHERE unit_id=1","fact receipt update"),
        ("","DELETE FROM unit_fact_receipts WHERE unit_id=1","fact receipt delete"),
    ];
    for (before,mutation,label) in cases {
        assert_invalidated(before,mutation);
        let _=label;
    }
}

#[test]
fn metadata_only_updates_preserve_escape_sidecars() {
    let db=fixture();
    db.execute("INSERT INTO escape_sidecar_v1(owner,generation,payload) VALUES('fn',1,'{}')",[]).unwrap();
    db.execute("UPDATE units SET size=999,mtime=123456 WHERE id=1",[]).unwrap();
    let count:i64=db.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    assert_eq!(count,1);
}

#[test]
fn rollback_restores_sidecar_and_source_receipt_atomically() {
    let mut db=fixture();
    db.execute("INSERT INTO escape_sidecar_v1(owner,generation,payload) VALUES('fn',1,'{}')",[]).unwrap();
    let tx=db.transaction().unwrap();
    tx.execute("UPDATE unit_fact_receipts SET fact_sha256='temporary' WHERE unit_id=1",[]).unwrap();
    let during:i64=tx.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    assert_eq!(during,0);
    tx.rollback().unwrap();
    let after:i64=db.query_row("SELECT count(*) FROM escape_sidecar_v1",[],|r|r.get(0)).unwrap();
    let receipt:String=db.query_row("SELECT fact_sha256 FROM unit_fact_receipts WHERE unit_id=1",[],|r|r.get(0)).unwrap();
    assert_eq!(after,1);
    assert_eq!(receipt,"fact-sha");
}

#[test]
fn migration_declares_all_twenty_two_invalidation_triggers() {
    let db=fixture();
    let count:i64=db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='trigger' AND name LIKE 'escape_invalidate_%'",
        [],|r|r.get(0)).unwrap();
    assert_eq!(count,22);
}
