use atto_index::{facts,ingest::{PreparedUnit,apply_refresh_with_identity},store::Store};
use std::collections::BTreeSet;
fn fixture(name:&str)->PreparedUnit{
    let unit=facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}.jsonl")).unwrap()).unwrap();
    let source=std::fs::read_to_string(format!("tests/fixtures/src/{name}.atto")).unwrap();
    PreparedUnit{unit,size:source.len() as i64,source,mtime_ns:1}
}
fn snapshot(s:&Store,table:&str)->Vec<String>{
    let mut stmt=s.conn.prepare(&format!("SELECT * FROM {table} ORDER BY rowid")).unwrap();
    let n=stmt.column_count();
    let rows=stmt.query_map([],|r|{
        let values=(0..n).map(|i|r.get::<_,rusqlite::types::Value>(i)).collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(format!("{values:?}"))
    }).unwrap();
    let mut rows=rows.collect::<rusqlite::Result<Vec<_>>>().unwrap();rows.sort();rows
}
#[test]
fn unchanged_function_rows_survive_changed_unit_and_match_clean(){
    let mut s=Store::open_memory().unwrap();let mut clean=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay")],&[],Some("cfg")).unwrap();
    apply_refresh_with_identity(&mut clean,0,&[fixture("pay_v2")],&[],Some("cfg")).unwrap();
    let same:BTreeSet<String>={
        let receipts=|s:&Store|{
            let mut st=s.conn.prepare("SELECT key,fact_sha256 FROM function_fact_receipts_v1").unwrap();
            let rows=st.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).unwrap();
            rows.collect::<rusqlite::Result<std::collections::BTreeMap<_,_>>>().unwrap()
        };
        let a=receipts(&s);let b=receipts(&clean);
        a.iter().filter(|(k,v)|b.get(*k)==Some(*v)).map(|(k,_)|k.clone()).collect()
    };
    assert!(!same.is_empty());
    s.conn.execute_batch("CREATE TEMP TABLE retained(key TEXT PRIMARY KEY);").unwrap();
    for k in &same{s.conn.execute("INSERT INTO retained VALUES(?1)",[k]).unwrap();}
    for table in ["functions","bindings","refs","field_refs","calls","flows","guards","sites","site_keys","function_fact_receipts_v1"]{
        let owner=if matches!(table,"functions"|"function_fact_receipts_v1"){"key"}else{"fn"};
        for event in ["DELETE","UPDATE"]{
            s.conn.execute_batch(&format!("CREATE TEMP TRIGGER protect_{table}_{event} BEFORE {event} ON {table} WHEN OLD.{owner} IN (SELECT key FROM retained) BEGIN SELECT RAISE(ABORT,'retained function rewritten'); END;")).unwrap();
        }
    }
    let (_,_,generation)=apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2")],&[],Some("cfg")).unwrap();
    assert_eq!(generation,2);
    assert_eq!(snapshot(&s,"unit_local_fact_bundles"),snapshot(&clean,"unit_local_fact_bundles"));
    assert_eq!(s.conn.query_row("SELECT COUNT(*) FROM vectors v JOIN units u ON v.unit_id=u.id WHERE v.source_sha256!=u.sha256 OR v.generation!=u.generation",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    clean.conn.execute("UPDATE vectors SET generation=?1",[generation]).unwrap();
    assert_eq!(snapshot(&s,"vectors"),snapshot(&clean,"vectors"));
    for table in ["functions","bindings","refs","field_refs","calls","flows","guards","sites","site_keys","function_fact_receipts_v1","unit_fact_receipts"]{
        assert_eq!(snapshot(&s,table),snapshot(&clean,table),"{table}");
    }
}

#[test]
fn late_insert_failure_does_not_publish_partial_unit_or_receipts(){
    let mut s=Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s,0,&[fixture("pay")],&[],Some("cfg")).unwrap();
    let tables=["units","vectors","unit_local_fact_bundles","unit_fact_receipts","function_fact_receipts_v1","functions","bindings","refs","field_refs","calls","flows","guards","sites","site_keys"];
    let before:Vec<_>=tables.iter().map(|t|snapshot(&s,t)).collect();
    s.conn.execute_batch("CREATE TRIGGER reject_changed_function BEFORE INSERT ON functions WHEN NEW.key='src/pay.atto::apply_discount/1' BEGIN SELECT RAISE(ABORT,'injected late failure'); END;").unwrap();
    assert!(apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2")],&[],Some("cfg")).is_err());
    assert_eq!(s.generation().unwrap(),1);
    for (table,old) in tables.iter().zip(before){assert_eq!(snapshot(&s,table),old,"{table}");}
}
#[test]
fn missing_receipts_and_configuration_changes_use_full_replacement(){
    for legacy in [true,false]{
        let mut s=Store::open_memory().unwrap();
        apply_refresh_with_identity(&mut s,0,&[fixture("pay")],&[],Some("cfg")).unwrap();
        if legacy{s.conn.execute("DELETE FROM function_fact_receipts_v1",[]).unwrap();}
        // A trigger detects the full unit replacement even when SQLite reuses
        // the deleted rowid. The same-identity receipt fast path cannot pass.
        s.conn.execute_batch("CREATE TRIGGER deny_unit_delete BEFORE DELETE ON units BEGIN SELECT RAISE(ABORT,'full replacement detected'); END;").unwrap();
        let config=if legacy{"cfg"}else{"new-cfg"};
        assert!(apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2")],&[],Some(config)).is_err());
        assert_eq!(s.generation().unwrap(),1);
        s.conn.execute_batch("DROP TRIGGER deny_unit_delete").unwrap();
        assert_eq!(apply_refresh_with_identity(&mut s,1,&[fixture("pay_v2")],&[],Some(config)).unwrap().2,2);
        let count:i64=s.conn.query_row("SELECT COUNT(*) FROM function_fact_receipts_v1",[],|r|r.get(0)).unwrap();
        assert_eq!(count,5);
    }
}
