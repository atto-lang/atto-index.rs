//! Prototype SQL only: never install this schema on production opens.
use atto_index::store::Store;
use rusqlite::Connection;

const SQL: &str = include_str!("../schema/htap_reference_counts_experimental.sql");

fn check(conn: &Connection) {
    let query = "WITH expected(kind,target,n) AS (
        SELECT 'binding',binding,count(*) FROM refs GROUP BY binding
        UNION ALL SELECT 'field',field,count(*) FROM field_refs GROUP BY field
        UNION ALL SELECT 'function',callee,count(*) FROM calls GROUP BY callee
      ), missing AS (SELECT * FROM expected EXCEPT SELECT * FROM htap_ref_counts),
      extra AS (SELECT * FROM htap_ref_counts EXCEPT SELECT * FROM expected)
      SELECT (SELECT count(*) FROM missing)+(SELECT count(*) FROM extra)";
    assert_eq!(conn.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn experimental_counts_follow_actual_schema_and_rollback() {
    let s = Store::open_memory().unwrap();
    s.conn.execute_batch(
        "PRAGMA recursive_triggers=ON;
         INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
         VALUES(1,'a.atto','a','synthetic','1','v1','accepted',1,0),
               (2,'b.atto','b','synthetic','1','v1','accepted',1,0);
         INSERT INTO refs(unit_id,binding,fn,access,line,col) VALUES
           (1,'shared','f','read',1,1),(1,'shared','f','read',1,1),(2,'shared','g','read',1,1);
         INSERT INTO field_refs(unit_id,field,fn,access,line,col) VALUES(1,'shared','f','read',1,1);
         INSERT INTO calls(unit_id,fn,callee,call_kind,certainty,line,col,args)
           VALUES(1,'f','shared','direct','EXACT',1,1,'[]');"
    ).unwrap();
    let tx = s.conn.unchecked_transaction().unwrap();
    tx.execute_batch(SQL).unwrap();
    tx.commit().unwrap();
    check(&s.conn);
    let tx = s.conn.unchecked_transaction().unwrap();
    tx.execute_batch("UPDATE refs SET binding='other' WHERE unit_id=1;
        DELETE FROM units WHERE id=2;
        INSERT INTO calls(unit_id,fn,callee,call_kind,certainty,line,col,args)
        VALUES(1,'f','shared','direct','EXACT',1,1,'[]');").unwrap();
    check(&tx);
    tx.rollback().unwrap();
    check(&s.conn);
    assert_eq!(s.conn.query_row("SELECT n FROM htap_ref_counts WHERE kind='binding' AND target='shared'", [], |r| r.get::<_,i64>(0)).unwrap(), 3);
    s.conn.execute("DELETE FROM units WHERE id=1", []).unwrap();
    check(&s.conn);
    assert_eq!(s.conn.query_row("SELECT count(*) FROM htap_ref_counts", [], |r| r.get::<_,i64>(0)).unwrap(), 1);
}

#[test]
fn experimental_counts_reject_missing_debit_and_integer_overflow() {
    let s = Store::open_memory().unwrap();
    s.conn.execute_batch("PRAGMA recursive_triggers=ON;
        INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
        VALUES(1,'a.atto','a','synthetic','1','v1','accepted',1,0);
        INSERT INTO refs(unit_id,binding,fn,access,line,col) VALUES(1,'x','f','read',1,1);").unwrap();
    let tx = s.conn.unchecked_transaction().unwrap();
    tx.execute_batch(SQL).unwrap();
    tx.commit().unwrap();
    let tx = s.conn.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM htap_ref_counts", []).unwrap();
    assert!(tx.execute("DELETE FROM refs", []).is_err());
    tx.rollback().unwrap();
    check(&s.conn);
    let tx = s.conn.unchecked_transaction().unwrap();
    tx.execute("UPDATE htap_ref_counts SET n=9223372036854775807", []).unwrap();
    assert!(tx.execute("INSERT INTO refs(unit_id,binding,fn,access,line,col) VALUES(1,'x','f','read',1,1)", []).is_err());
    tx.rollback().unwrap();
    check(&s.conn);
}

#[test]
fn experimental_rollup_tracks_real_ingest_refresh_and_removal() {
    use atto_index::{facts, ingest};
    let mut s = Store::open_memory().unwrap();
    s.conn.execute_batch("PRAGMA recursive_triggers=ON;").unwrap();
    let rust = facts::parse(include_str!("parity/chain.rs.jsonl")).unwrap();
    let java = facts::parse(include_str!("parity/chain.java.jsonl")).unwrap();
    let source = include_str!("parity/chain.atto");
    ingest::replace_unit(&mut s, &rust, Some(source), 0, 0).unwrap();
    let tx = s.conn.unchecked_transaction().unwrap();
    tx.execute_batch(SQL).unwrap();
    tx.commit().unwrap();
    check(&s.conn);
    let base = s.generation().unwrap();
    let retry = ingest::replace_unit(&mut s, &rust, Some(source), 0, 0).unwrap();
    assert_eq!(retry.generation, base);
    check(&s.conn);

    // Failure after the staged replacement must roll back facts, totals and generation.
    s.conn.execute_batch("CREATE TRIGGER fail_htap_generation BEFORE UPDATE ON meta
        WHEN OLD.key='generation' BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let before: (i64, String) = s.conn.query_row(
        "SELECT count(*),compiler FROM units", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert!(ingest::replace_unit(&mut s, &java, Some(source), 0, 0).is_err());
    assert_eq!(s.generation().unwrap(), base);
    let after: (i64, String) = s.conn.query_row(
        "SELECT count(*),compiler FROM units", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(before, after);
    check(&s.conn);
    s.conn.execute_batch("DROP TRIGGER fail_htap_generation;").unwrap();

    let path = java.path.clone();
    let prepared = ingest::PreparedUnit { unit: java, source: source.to_owned(), size: 0, mtime_ns: 0 };
    let (_, _, committed) = ingest::apply_refresh(&mut s, base, &[prepared], &[]).unwrap();
    assert_eq!(committed, base+1);
    check(&s.conn);
    assert!(ingest::apply_refresh(&mut s, base, &[], &[path.clone()]).is_err());
    assert_eq!(s.generation().unwrap(), committed);
    check(&s.conn);
    assert_eq!(s.remove_units(&[path]).unwrap(), 1);
    check(&s.conn);
    assert_eq!(s.conn.query_row("SELECT count(*) FROM htap_ref_counts", [], |r| r.get::<_,i64>(0)).unwrap(), 0);
}
