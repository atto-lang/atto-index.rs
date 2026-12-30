//! Force a process exit without SQLite or Rust cleanup, before and after commit.
use atto_index::{facts, ingest, store::Store};
use std::{path::PathBuf, process::Command};

#[test]
fn recover_uncheckpointed_publication_and_discard_spilled_writes() {
    const CHILD: &str = "ATTO_TEST_WAL_CHILD_DIR";
    if let Some(dir) = std::env::var_os(CHILD) {
        let mut store = Store::open(&PathBuf::from(dir).join("db")).unwrap();
        store
            .conn
            .execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA cache_size=4;")
            .unwrap();
        let unit = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
        ingest::replace_unit(&mut store, &unit, None, 0, 0).unwrap();
        if std::env::var_os("ATTO_TEST_WAL_SPILL").is_some() {
            store
                .conn
                .execute_batch(
                    "BEGIN IMMEDIATE;
                 DELETE FROM units;
                 UPDATE meta SET value='2' WHERE key='generation';
                 CREATE TABLE scratch(payload BLOB);
                 INSERT INTO scratch VALUES(zeroblob(1048576));",
                )
                .unwrap();
            assert!(!store.conn.is_autocommit());
        }
        std::process::exit(23);
    }
    for spill in [false, true] {
        let dir = std::env::temp_dir().join(format!("atto-wal-{}-{spill}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "recover_uncheckpointed_publication_and_discard_spilled_writes",
            ])
            .env(CHILD, &dir)
            .env_remove("ATTO_TEST_WAL_SPILL");
        if spill {
            child.env("ATTO_TEST_WAL_SPILL", "1");
        }
        assert_eq!(child.status().unwrap().code(), Some(23));
        let bytes = dir.join("db-wal").metadata().unwrap().len();
        assert!(bytes > if spill { 524288 } else { 0 });
        {
            let store = Store::open(&dir.join("db")).unwrap();
            assert_eq!(store.generation().unwrap(), 1);
            assert_eq!(store.unit_inventory().unwrap().len(), 1);
            let query = |sql| {
                store
                    .conn
                    .query_row(sql, [], |r| r.get::<_, i64>(0))
                    .unwrap()
            };
            assert_eq!(
                query("SELECT count(*) FROM sqlite_schema WHERE name='scratch'"),
                0
            );
            assert_eq!(query("SELECT count(*) FROM units u JOIN unit_fact_receipts r ON r.unit_id=u.id JOIN unit_local_fact_bundles b ON b.unit_id=u.id WHERE u.generation=1 AND u.path='src/pay.atto'"),1);
            assert_eq!(query("SELECT count(*) FROM pragma_foreign_key_check"), 0);
            assert_eq!(
                store
                    .conn
                    .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                    .unwrap(),
                "ok"
            );
            assert_eq!(store.checkpoint_passive().unwrap().pending(), Some(0));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
