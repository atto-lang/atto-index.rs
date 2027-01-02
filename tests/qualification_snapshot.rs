use atto_index::{query::Index,store::Store};
use serde_json::json;

#[test]
fn snapshot_catalog_equivalence() {
    let mut db=Store::open_memory().unwrap();
    for indexed in [false,true] {
        if indexed { db.conn.execute_batch(include_str!("../schema/fast_snapshots_v1.sql")).unwrap(); }
        let tx=db.conn.transaction().unwrap();
        let read=|| Index::new(&tx).snapshot().unwrap();
        assert_eq!(read()["rejected_units"],json!(null));
        tx.execute_batch("INSERT INTO units(path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
            VALUES('a','x','test','1','1','accepted',1,1),('b','y','test','1','1','rejected',1,1)").unwrap();
        assert_eq!(read()["units"],2);
        assert_eq!(read()["rejected_units"],1);
        tx.execute_batch("UPDATE units SET outcome='accepted'").unwrap();
        assert_eq!(read()["rejected_units"],0);
        tx.rollback().unwrap();
    }
}
