use atto_index::{facts, ingest::{apply_refresh_with_identity, PreparedUnit}, store::Store};
use rusqlite::types::Value;

fn fixture(name: &str, source: &str) -> PreparedUnit {
    let unit = facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()).unwrap();
    let source = std::fs::read_to_string(format!("tests/fixtures/src/{source}")).unwrap();
    PreparedUnit { size: source.len() as i64, mtime_ns: 1, unit, source }
}
fn snapshot(pay: usize, actors: bool) -> Vec<PreparedUnit> {
    let mut out = Vec::new();
    match pay {
        0 => {},
        1 => out.push(fixture("pay.jsonl", "pay.atto")),
        2 => out.push(fixture("pay_v2.jsonl", "pay_v2.atto")),
        _ => unreachable!(),
    }
    if actors { out.push(fixture("actors.jsonl", "actors.atto")); }
    out
}
// Compare the actual persisted fact multiset, including duplicate occurrences,
// not just a header digest. Exclude surrogate row IDs and publication epochs.
fn projection(s: &Store) -> Vec<Vec<String>> {
    let queries = [
        "SELECT path,sha256,size,mtime_ns,compiler,compiler_version,compiler_git_sha,schema,outcome,diagnostic,lines,source FROM units",
        "SELECT u.path,t.fact_sha256 FROM unit_fact_receipts t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,t.key,qname,arity,owner,ret,suspends,line,col,end_line,coverage,gaps,rejected FROM functions t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,t.key,fn,name,type,mutable,role,param_index,line,col FROM bindings t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,binding,fn,access,line,col,guard FROM refs t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,field,fn,access,line,col,guard FROM field_refs t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,fn,callee,call_kind,certainty,line,col,guard,args FROM calls t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,fn,dst,src,rel,line,col,guard FROM flows t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,t.key,fn,parent,form,arm,line,col,text,reads,negates FROM guards t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,fn,line,col,guard FROM sites t JOIN units u ON t.unit_id=u.id",
        "SELECT u.path,t.key,fn,line,col,guard FROM site_keys t JOIN units u ON t.unit_id=u.id",
        "SELECT key,value FROM meta WHERE key='refresh_identity_v1'",
    ];
    queries.iter().map(|sql| {
        let mut st = s.conn.prepare(sql).unwrap();
        let n = st.column_count();
        let mut rows = st.query_map([], |r| {
            let vals = (0..n).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(format!("{vals:?}"))
        }).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        rows.sort();
        rows
    }).collect()
}
#[test]
fn production_refresh_equals_clean_rebuild_for_bounded_fixture_transitions() {
    let mut cases = 0;
    for old in 0..6 {
        for new in 0..6 {
            for p in ["a", "b"] {
                for q in ["a", "b"] {
                    let (op, oa) = (old / 2, old % 2 == 1);
                    let (np, na) = (new / 2, new % 2 == 1);
                    let mut incremental = Store::open_memory().unwrap();
                    let mut clean = Store::open_memory().unwrap();
                    let (_, _, g) = apply_refresh_with_identity(&mut incremental, 0, &snapshot(op, oa), &[], Some(p)).unwrap();
                    let mut removed = Vec::new();
                    if op != 0 && np == 0 { removed.push("src/pay.atto".into()); }
                    if oa && !na { removed.push("src/actors.atto".into()); }
                    let mut changed = snapshot(np, na);
                    if p == q {
                        changed.retain(|f| match f.unit.path.as_str() {
                            "src/pay.atto" => op != np,
                            "src/actors.atto" => oa != na,
                            x => panic!("unexpected fixture path: {x}"),
                        });
                    }
                    let (_, _, next) = apply_refresh_with_identity(&mut incremental, g, &changed, &removed, Some(q)).unwrap();
                    apply_refresh_with_identity(&mut clean, 0, &snapshot(np, na), &[], Some(q)).unwrap();
                    assert_eq!(projection(&incremental), projection(&clean), "old={old} new={new} {p}->{q}");
                    assert_eq!(apply_refresh_with_identity(&mut incremental, next, &snapshot(np, na), &[], Some(q)).unwrap(), (0,0,next));
                    assert_eq!(projection(&incremental), projection(&clean));
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 144);
}
#[test]
fn publication_fault_rolls_back_full_fact_inventory_and_reopen() {
    struct Temp(std::path::PathBuf);
    impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    let dir = Temp(std::env::temp_dir().join(format!("atto-refresh-fault-{}", std::process::id())));
    std::fs::create_dir(&dir.0).unwrap();
    let path = dir.0.join("index.db");
    let mut writer = Store::open(&path).unwrap();
    apply_refresh_with_identity(&mut writer, 0, &snapshot(1,true), &[], Some("a")).unwrap();
    let before = projection(&writer);
    let reader = Store::open_readonly(&path).unwrap();
    writer.conn.execute_batch("CREATE TRIGGER deny_publication BEFORE UPDATE OF value ON meta WHEN OLD.key='generation' BEGIN SELECT RAISE(ABORT,'injected publication fault'); END;").unwrap();
    let err = apply_refresh_with_identity(&mut writer, 1, &snapshot(2,false), &["src/actors.atto".into()], Some("b")).unwrap_err();
    assert!(err.contains("injected publication fault"), "{err}");
    assert_eq!(writer.generation().unwrap(), 1);
    assert_eq!(projection(&writer), before);
    assert_eq!(projection(&reader), before);
    drop(writer);
    assert!(Store::open(&path).is_err(), "unexpected persistent trigger must block reopen");
    assert!(Store::open_readonly(&path).is_err());
    rusqlite::Connection::open(&path).unwrap().execute_batch("DROP TRIGGER deny_publication").unwrap();
    let mut writer = Store::open(&path).unwrap();
    assert_eq!(projection(&writer), before);
    reader.read_snapshot(|s| {
        assert_eq!(s.generation()?, 1);
        assert_eq!(projection(s), before);
        apply_refresh_with_identity(&mut writer, 1, &snapshot(2,false), &["src/actors.atto".into()], Some("b"))?;
        assert_eq!(s.generation()?, 1);
        assert_eq!(projection(s), before);
        Ok(())
    }).unwrap();
    assert_eq!(reader.generation().unwrap(), 2);
    assert_eq!(projection(&reader), projection(&writer));
    assert_ne!(projection(&reader), before);
}

#[test]
fn stale_and_incomplete_refreshes_preserve_clean_equivalence() {
    // Repeated edits, deletions, re-additions, and identity changes on the real Store.
    let mut incremental = Store::open_memory().unwrap();
    let mut generation = 0;
    let mut previous = (0, false);
    let states = [(1, true), (2, true), (0, true), (1, false), (2, true), (0, false)];
    for (i, (pay, actors)) in states.into_iter().enumerate() {
        let identity = if i % 2 == 0 { "compiler-a" } else { "compiler-b" };
        let before = projection(&incremental);
        let mut candidate = snapshot(pay, actors);
        candidate.reverse();
        let mut removed = Vec::new();
        if previous.0 != 0 && pay == 0 {
            removed.push("src/pay.atto".into());
        }
        if previous.1 && !actors {
            removed.push("src/actors.atto".into());
        }
        if generation > 0 {
            assert!(apply_refresh_with_identity(
                &mut incremental, generation - 1, &candidate, &removed, Some(identity)
            ).is_err());
            assert_eq!(incremental.generation().unwrap(), generation);
            assert_eq!(projection(&incremental), before);
            if previous.0 != 0 || previous.1 {
                assert!(apply_refresh_with_identity(
                    &mut incremental, generation, &[], &[], Some(identity)
                ).is_err());
                assert_eq!(incremental.generation().unwrap(), generation);
                assert_eq!(projection(&incremental), before);
            }
        }
        let (_, _, next) = apply_refresh_with_identity(
            &mut incremental, generation, &candidate, &removed, Some(identity)
        ).unwrap();
        assert_eq!(next, generation + 1);
        generation = next;
        let mut clean = Store::open_memory().unwrap();
        apply_refresh_with_identity(&mut clean, 0, &snapshot(pay, actors), &[], Some(identity)).unwrap();
        assert_eq!(projection(&incremental), projection(&clean), "edit={i}");
        previous = (pay, actors);
    }
}

#[test]
fn rejected_refresh_preserves_every_fact_and_unaffected_unit_is_not_rewritten() {
    let mut s = Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut s, 0, &snapshot(1, true), &[], Some("a")).unwrap();
    let before = projection(&s);
    let unchanged: (i64, i64) = s.conn.query_row(
        "SELECT id,generation FROM units WHERE path='src/actors.atto'", [], |r| Ok((r.get(0)?, r.get(1)?))
    ).unwrap();
    // Make accidental rewriting of an unrelated unit observable even if a
    // delete/reinsert were to receive the same SQLite rowid.
    s.conn.execute_batch("CREATE TRIGGER forbid_unaffected_delete BEFORE DELETE ON units
        WHEN OLD.path='src/actors.atto' BEGIN SELECT RAISE(ABORT,'unaffected unit deleted'); END;
        CREATE TRIGGER forbid_unaffected_update BEFORE UPDATE ON units
        WHEN OLD.path='src/actors.atto' BEGIN SELECT RAISE(ABORT,'unaffected unit updated'); END;").unwrap();
    let mut forged = fixture("pay_v2.jsonl", "pay_v2.atto");
    forged.source.push(' ');
    assert!(apply_refresh_with_identity(&mut s, 1, &[forged], &[], Some("a")).unwrap_err().contains("source hash mismatch"));
    assert!(apply_refresh_with_identity(&mut s, 1, &snapshot(2, false), &["src/pay.atto".into()], Some("a")).unwrap_err().contains("duplicate refresh deletion"));
    assert!(apply_refresh_with_identity(&mut s, 1,
        &[fixture("pay_v2.jsonl", "pay_v2.atto"), fixture("pay_v2.jsonl", "pay_v2.atto")], &[], Some("a"))
        .unwrap_err().contains("duplicate refresh unit"));
    // Failure occurs after the changed unit has been inserted inside the
    // write transaction; checking all fact tables detects partial rollback.
    assert!(apply_refresh_with_identity(&mut s, 1, &snapshot(2, false), &["missing.atto".into()], Some("a"))
        .unwrap_err().contains("refresh deletion missing"));
    assert_eq!(s.generation().unwrap(), 1);
    assert_eq!(projection(&s), before);
    let (_, _, generation) = apply_refresh_with_identity(&mut s, 1, &snapshot(2, true), &[], Some("a")).unwrap();
    assert_eq!(generation, 2);
    let retained: (i64, i64) = s.conn.query_row(
        "SELECT id,generation FROM units WHERE path='src/actors.atto'", [], |r| Ok((r.get(0)?, r.get(1)?))
    ).unwrap();
    assert_eq!(retained, unchanged);
    let mut clean = Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut clean, 0, &snapshot(2, true), &[], Some("a")).unwrap();
    assert_eq!(projection(&s), projection(&clean));
}
