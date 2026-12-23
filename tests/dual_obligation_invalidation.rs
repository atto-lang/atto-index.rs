//! Storage-level regression for both obligation encodings, not parser proof.
use rusqlite::{params, Connection};

const SCHEMA: &str = include_str!("../schema/error_inventory_v1.sql");

#[test]
fn dual_child_invalidation_is_atomic_and_additive() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;
        CREATE TABLE units(id INTEGER PRIMARY KEY); INSERT INTO units VALUES(1);",
    )
    .unwrap();
    db.execute_batch(SCHEMA).unwrap();
    // Simulate the existing dense-only schema, then run the additive migration twice.
    db.execute_batch("DROP TRIGGER error_sparse_obligation_invalidate_v1;")
        .unwrap();
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    db.execute(
        "INSERT INTO error_inventory_v1 VALUES(1,0,0,?1,NULL,'COMPATIBILITY',?1,?2,?2)",
        params![a, b"fixture".as_slice()],
    )
    .unwrap();
    for boundary in ["CLOSED", "CALLABLE"] {
        db.execute(
            "INSERT INTO error_path_inventory_v1 VALUES(1,0,0,?1,?2,?2,?3)",
            params![boundary, a, b"path A".as_slice()],
        )
        .unwrap();
        for table in ["error_obligation_inventory_v1", "error_path_obligation_v1"] {
            db.execute(
                &format!("INSERT INTO {table} VALUES(1,0,0,?1,?2,?2,?3)"),
                params![boundary, a, b"child".as_slice()],
            )
            .unwrap();
        }
    }
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let check = |closed: i64| {
        for table in ["error_obligation_inventory_v1", "error_path_obligation_v1"] {
            for (boundary, expected) in [("CLOSED", closed), ("CALLABLE", 1)] {
                let count: i64 = db
                    .query_row(
                        &format!("SELECT count(*) FROM {table} WHERE boundary=?1"),
                        [boundary],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(count, expected, "{table}/{boundary}");
            }
        }
    };
    db.execute(
        "UPDATE error_path_inventory_v1 SET wire_sha256=?1 WHERE boundary='CLOSED'",
        [&a],
    )
    .unwrap();
    check(1);
    db.execute_batch("BEGIN").unwrap();
    db.execute(
        "UPDATE error_path_inventory_v1 SET wire_sha256=?1 WHERE boundary='CLOSED'",
        [&b],
    )
    .unwrap();
    check(0);
    db.execute_batch("ROLLBACK").unwrap();
    check(1);
    db.execute(
        "UPDATE error_path_inventory_v1 SET wire_sha256=?1 WHERE boundary='CLOSED'",
        [&b],
    )
    .unwrap();
    check(0);
    db.execute(
        "UPDATE error_path_inventory_v1 SET wire_sha256=?1 WHERE boundary='CLOSED'",
        [&a],
    )
    .unwrap();
    check(0);
}
