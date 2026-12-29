//! Test-only grouped publication pilot using the real refresh transaction.
use crate::{
    facts,
    ingest::{apply_refresh_in_tx, PreparedUnit},
    store::Store,
};
use rusqlite::{Connection, TransactionBehavior};

fn fixture(name: &str) -> PreparedUnit {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let unit = facts::parse(&std::fs::read_to_string(root.join(format!("{name}.jsonl"))).unwrap())
        .unwrap();
    let source = std::fs::read_to_string(root.join(format!("src/{name}.atto"))).unwrap();
    PreparedUnit {
        unit,
        size: source.len() as i64,
        source,
        mtime_ns: 0,
    }
}

fn exact(db: &Connection, expected: i64) {
    let pins:(i64,i64) = db.query_row(
        "SELECT CAST(value AS INTEGER), (SELECT generation FROM pilot_pin) FROM meta WHERE key='generation'",
        [], |r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(pins, (expected, expected));
    let drift: i64 = db
        .query_row(
            "WITH census(kind,target,n) AS (
        SELECT 'binding',binding,count(*) FROM refs GROUP BY binding
        UNION ALL SELECT 'field',field,count(*) FROM field_refs GROUP BY field
        UNION ALL SELECT 'function',callee,count(*) FROM calls GROUP BY callee
    ), summary AS (SELECT kind,target,sum(n) FROM pilot GROUP BY kind,target),
    missing AS (SELECT * FROM census EXCEPT SELECT * FROM summary),
    extra AS (SELECT * FROM summary EXCEPT SELECT * FROM census)
    SELECT (SELECT count(*) FROM missing)+(SELECT count(*) FROM extra)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(drift, 0);
}

fn refresh(
    s: &mut Store,
    base: i64,
    units: &[PreparedUnit],
    removed: &[String],
) -> crate::Result<i64> {
    let tx = s
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(crate::err)?;
    let (_, _, next) = apply_refresh_in_tx(&tx, base, units, removed, Some("pilot"))?;
    if next != base {
        for path in units.iter().map(|p| &p.unit.path).chain(removed) {
            tx.execute("DELETE FROM pilot WHERE path=?1", [path])
                .map_err(crate::err)?;
            for (kind, table, column) in [
                ("binding", "refs", "binding"),
                ("field", "field_refs", "field"),
                ("function", "calls", "callee"),
            ] {
                tx.execute(
                    &format!(
                        "INSERT INTO pilot(path,kind,target,n)
                    SELECT ?1,?2,t.{column},count(*) FROM {table} t JOIN units u ON u.id=t.unit_id
                    WHERE u.path=?1 GROUP BY t.{column}"
                    ),
                    rusqlite::params![path, kind],
                )
                .map_err(crate::err)?;
            }
        }
        let updated = tx
            .execute(
                "UPDATE pilot_pin SET generation=?1 WHERE generation=?2",
                [next, base],
            )
            .map_err(crate::err)?;
        if updated != 1 {
            return Err("stale summary".into());
        }
    }
    exact(&tx, next);
    tx.commit().map_err(crate::err)?;
    Ok(next)
}

#[test]
fn grouped_refresh_matches_census_and_rolls_back_on_publication_error() {
    let mut s = Store::open_memory().unwrap();
    s.conn
        .execute_batch(
            "CREATE TABLE pilot(path TEXT,kind TEXT,target TEXT,n INTEGER NOT NULL CHECK(n>0),
        PRIMARY KEY(path,kind,target)) WITHOUT ROWID;
        CREATE TABLE pilot_pin(generation INTEGER NOT NULL);
        INSERT INTO pilot_pin VALUES(0);",
        )
        .unwrap();
    assert_eq!(
        refresh(&mut s, 0, &[fixture("pay"), fixture("actors")], &[]).unwrap(),
        1
    );
    let before = s.conn.total_changes();
    assert_eq!(refresh(&mut s, 1, &[fixture("pay")], &[]).unwrap(), 1);
    assert_eq!(before, s.conn.total_changes());
    assert!(refresh(&mut s, 0, &[fixture("pay_v2")], &[]).is_err());
    s.conn.execute_batch("CREATE TRIGGER deny_pin BEFORE UPDATE ON pilot_pin BEGIN SELECT RAISE(ABORT,'late fault'); END;").unwrap();
    let removed = ["src/actors.atto".to_owned()];
    assert!(refresh(&mut s, 1, &[fixture("pay_v2")], &removed)
        .unwrap_err()
        .contains("late fault"));
    exact(&s.conn, 1);
    assert_eq!(s.unit_inventory().unwrap().len(), 2);
    s.conn.execute_batch("DROP TRIGGER deny_pin;").unwrap();
    assert_eq!(
        refresh(&mut s, 1, &[fixture("pay_v2")], &removed).unwrap(),
        2
    );
    exact(&s.conn, 2);
    assert_eq!(
        refresh(&mut s, 2, &[], &["src/pay.atto".into()]).unwrap(),
        3
    );
    exact(&s.conn, 3);
    assert_eq!(
        s.conn
            .query_row("SELECT count(*) FROM pilot", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
