//! Database-level dependency invalidation; synthetic rows, not compiler receipts.
use rusqlite::{params, Connection};

#[test]
fn graph_publication_change_cascades_to_both_obligation_formats() {
    let schema = include_str!("../schema/error_inventory_v1.sql");
    // Each update mutates exactly one of the eight tracked identity fields.
    // The corresponding restoration probes ABA non-resurrection.
    let fields = [
        ("fact_generation=1", "fact_generation=0"),
        ("unit_generation=1", "unit_generation=0"),
        (
            "fact_sha256=replace(fact_sha256,'a','b')",
            "fact_sha256=replace(fact_sha256,'b','a')",
        ),
        ("refresh_identity='new'", "refresh_identity=NULL"),
        ("profile='STRICT'", "profile='COMPATIBILITY'"),
        (
            "graph_sha256=replace(graph_sha256,'a','b')",
            "graph_sha256=replace(graph_sha256,'b','a')",
        ),
        ("sites_wire=X'42'", "sites_wire=X'41'"),
        ("calls_wire=X'42'", "calls_wire=X'41'"),
    ];
    let tables = [
        "error_path_inventory_v1",
        "error_obligation_inventory_v1",
        "error_path_obligation_v1",
    ];
    for (change, restore) in fields {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;
            CREATE TABLE units(id INTEGER PRIMARY KEY); INSERT INTO units VALUES(1),(2);",
        )
        .unwrap();
        db.execute_batch(schema).unwrap();
        db.execute_batch("DROP TRIGGER error_graph_path_invalidate_v1")
            .unwrap();
        let hash = "a".repeat(64);
        for unit in [1, 2] {
            db.execute("INSERT INTO error_inventory_v1 VALUES(?1,0,0,?2,NULL,'COMPATIBILITY',?2,X'41',X'41')",params![unit,hash]).unwrap();
            for boundary in ["CALLABLE", "CLOSED"] {
                for table in tables {
                    db.execute(
                        &format!("INSERT INTO {table} VALUES(?1,0,0,?2,?3,?3,X'41')"),
                        params![unit, boundary, hash],
                    )
                    .unwrap();
                }
            }
        }
        db.execute_batch(schema).unwrap();
        db.execute_batch(schema).unwrap();
        let check = |expected: i64| {
            for table in tables {
                for (unit, count) in [(1, expected), (2, 2)] {
                    let actual: i64 = db
                        .query_row(
                            &format!("SELECT count(*) FROM {table} WHERE unit_id=?1"),
                            [unit],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert_eq!(actual, count, "{table}/{unit}/{change}");
                }
            }
        };
        db.execute_batch("UPDATE error_inventory_v1 SET refresh_identity=NULL WHERE unit_id=1")
            .unwrap();
        check(2);
        db.execute_batch("BEGIN").unwrap();
        db.execute_batch(&format!(
            "UPDATE error_inventory_v1 SET {change} WHERE unit_id=1"
        ))
        .unwrap();
        check(0);
        db.execute_batch("ROLLBACK").unwrap();
        check(2);
        db.execute_batch(&format!(
            "UPDATE error_inventory_v1 SET {change} WHERE unit_id=1"
        ))
        .unwrap();
        check(0);
        db.execute_batch(&format!(
            "UPDATE error_inventory_v1 SET {restore} WHERE unit_id=1"
        ))
        .unwrap();
        check(0);
    }
}
