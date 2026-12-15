//! High-fanout reference pages must fit the existing materialization budget.
//! Synthetic rows exercise the production Rust query, not compiler parity.
use atto_index::{query::Index, store::Store};

#[test]
fn high_fanout_reference_pages_preserve_exact_multiset_counts() {
    let store = Store::open_memory().unwrap();
    store.conn.execute_batch(
        "INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
          VALUES(1,'a.atto','synthetic','test','1','atto-index-facts-v1','accepted',1,0);
         INSERT INTO functions(unit_id,key,qname,arity,owner,ret,suspends,line,col,end_line,coverage,gaps)
          VALUES(1,'a.atto::f/0','f',0,'','void',0,1,1,1,'full','[]');
         INSERT INTO bindings(unit_id,key,fn,name,type,mutable,role,line,col)
          VALUES(1,'a.atto::f/0#x@0','a.atto::f/0','x','int',0,'local',1,1);
         WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<20000)
          INSERT INTO refs(unit_id,binding,fn,access,line,col)
          SELECT 1,'a.atto::f/0#x@0','a.atto::f/0','read',1,1 FROM n;
         WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<20000)
          INSERT INTO field_refs(unit_id,field,fn,access,line,col)
          SELECT 1,'a.atto::field:C.x','a.atto::f/0','read',1,1 FROM n;
         WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<20000)
          INSERT INTO calls(unit_id,fn,callee,call_kind,certainty,line,col,args)
          SELECT 1,'a.atto::f/0','a.atto::f/0','direct','EXACT',1,1,'[]' FROM n;"
    ).unwrap();
    let ix = Index::new(&store.conn);
    for key in ["a.atto::f/0#x@0", "a.atto::field:C.x", "a.atto::f/0"] {
        for limit in [0, 1, 10] {
            let result = ix.references(key, limit).unwrap();
            assert_eq!(result["total"], 20_000);
            assert_eq!(result["references"].as_array().unwrap().len(), limit);
            assert_eq!(result["truncated"], true);
            assert!(store.conn.is_autocommit());
        }
        store.read_snapshot(|s| {
            let result = Index::new(&s.conn).references(key, 3)?;
            assert_eq!(result["total"], 20_000);
            assert_eq!(result["references"].as_array().unwrap().len(), 3);
            assert!(!s.conn.is_autocommit());
            Ok(())
        }).unwrap();
    }
    let absent = ix.references("a.atto::field:C.missing", 10).unwrap();
    assert_eq!(absent["total"], 0);
    assert_eq!(absent["truncated"], false);
    assert!(absent["references"].as_array().unwrap().is_empty());
}
