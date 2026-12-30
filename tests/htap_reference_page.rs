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

#[test]
fn historical_rust_java_reference_cardinality_matches_independent_fact_oracle() {
    use atto_index::{facts, ingest, parity};
    use std::collections::BTreeMap;

    for (source, rust, java) in [
        (include_str!("parity/bools.atto"), include_str!("parity/bools.rs.jsonl"), include_str!("parity/bools.java.jsonl")),
        (include_str!("parity/chain.atto"), include_str!("parity/chain.rs.jsonl"), include_str!("parity/chain.java.jsonl")),
        (include_str!("parity/nested.atto"), include_str!("parity/nested.rs.jsonl"), include_str!("parity/nested.java.jsonl")),
        (include_str!("parity/pay.atto"), include_str!("parity/pay.rs.jsonl"), include_str!("parity/pay.java.jsonl")),
        (include_str!("parity/reassign.atto"), include_str!("parity/reassign.rs.jsonl"), include_str!("parity/reassign.java.jsonl")),
    ] {
        // These are checked-in historical facts, not freshly executed compilers.
        assert_eq!(parity::compare_source_bound(rust, java, source.as_bytes()).unwrap()["source_bound_profile_match"], true);
        let mut inventories = Vec::new();
        for stream in [rust, java] {
            let unit = facts::parse(stream).unwrap();
            let mut store = Store::open_memory().unwrap();
            ingest::replace_unit(&mut store, &unit, Some(source), 0, 0).unwrap();
            let ix = Index::new(&store.conn);
            let mut inventory = BTreeMap::new();
            for record in &unit.records {
                let (kind, field) = match record["kind"].as_str() {
                    Some("function") => ("call", "callee"),
                    Some("binding") => ("ref", "binding"),
                    _ => continue,
                };
                let id = record["id"].as_str().unwrap();
                let expected = unit.records.iter().filter(|r| {
                    r["kind"].as_str() == Some(kind) && r[field].as_str() == Some(id)
                }).count();
                let key = format!("{}::{}", unit.path, id);
                assert!(inventory.insert(key.clone(), expected).is_none());
                for limit in [0, 1, 10] {
                    let result = ix.references(&key, limit).unwrap();
                    assert_eq!(result["total"].as_u64(), Some(expected as u64), "{key}");
                    assert_eq!(result["references"].as_array().unwrap().len(), expected.min(limit), "{key}");
                    assert_eq!(result["truncated"], expected > limit, "{key}");
                }
            }
            assert!(!inventory.is_empty());
            assert!(inventory.values().any(|count| *count > 0));
            inventories.push(inventory);
        }
        assert_eq!(inventories[0], inventories[1]);
    }
}
