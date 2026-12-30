use atto_index::{facts, ingest, mcp, scan_status, store::Store, QueryControl};
use std::{
    thread,
    time::{Duration, Instant},
};

fn token() -> QueryControl {
    QueryControl::new(Instant::now() + Duration::from_secs(10))
}
fn status(s: &Store, c: &QueryControl) -> atto_index::Result<serde_json::Value> {
    mcp::call_tool_controlled(s, None, "atto_index_status", &serde_json::json!({}), c)
}

#[test]
fn cancellation_and_expiry_release_reader_resources() {
    const CHILD: &str = "ATTO_CONTROL_CHILD";
    if std::env::var_os(CHILD).is_none() {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("ATTO_INDEX_SCAN_LIMIT", "1")
            .env("ATTO_INDEX_SCAN_ADAPTIVE", "0")
            .args([
                "--exact",
                "cancellation_and_expiry_release_reader_resources"
            ])
            .status()
            .unwrap()
            .success());
        return;
    }
    let dir = std::env::temp_dir().join(format!("atto-control-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("db");
    {
        let mut w = Store::open(&path).unwrap();
        let r = Store::open_readonly(&path).unwrap();
        let gate = || scan_status().unwrap().unwrap();
        assert!(w.read_snapshot_controlled(&token(), |_| Ok(())).is_err());
        assert!(status(&r, &QueryControl::new(Instant::now()))
            .unwrap_err()
            .contains("deadline"));
        r.read_snapshot_controlled(&token(), |s| {
            assert!(status(s, &token()).unwrap_err().contains("nested"));
            let c = token();
            let other = c.clone();
            let second = Store::open_readonly(&path)?;
            let waiter = thread::spawn(move || {
                assert!(status(&second, &other).unwrap_err().contains("cancelled"));
                let deadline = QueryControl::new(Instant::now() + Duration::from_millis(25));
                assert!(status(&second, &deadline).unwrap_err().contains("deadline"));
                assert!(second.conn.is_autocommit());
            });
            while gate().waiting == 0 {
                assert!(!waiter.is_finished());
                thread::yield_now();
            }
            c.cancel();
            waiter.join().unwrap();
            assert_eq!(gate().waiting, 0);
            Ok(())
        })
        .unwrap();
        let c = token();
        let unit = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
        w.checkpoint_passive().unwrap();
        const SLOW: &str = "WITH RECURSIVE n(x) AS (
            VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<100000000
        ) SELECT SUM(x) FROM n";
        let interrupted = |s: &Store| {
            let result = s.conn.query_row(SLOW, [], |row| row.get::<_, i64>(0));
            assert_eq!(
                result.unwrap_err().sqlite_error_code(),
                Some(rusqlite::ErrorCode::OperationInterrupted)
            );
        };
        let err = r
            .read_snapshot_controlled(&c, |s| {
                ingest::replace_unit(&mut w, &unit, None, 0, 0)?;
                assert!(w.checkpoint_passive()?.pending().unwrap() > 0);
                s.with_query_budget(|| Ok(()))?;
                let other = c.clone();
                let cancel = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(10));
                    other.cancel()
                });
                interrupted(s);
                cancel.join().unwrap();
                Ok(())
            })
            .unwrap_err();
        assert!(err.contains("cancelled"));
        assert!(r.conn.is_autocommit());
        assert_eq!(w.checkpoint_passive().unwrap().pending(), Some(0));
        let vm = token();
        let err = r
            .read_snapshot_controlled(&vm, |s| {
                s.with_query_budget(|| {
                    vm.cancel();
                    interrupted(s);
                    Ok(())
                })
            })
            .unwrap_err();
        assert!(err.contains("cancelled"));
        let deadline = QueryControl::new(Instant::now() + Duration::from_millis(30));
        let err = r
            .read_snapshot_controlled(&deadline, |s| {
                interrupted(s);
                Ok(())
            })
            .unwrap_err();
        assert!(err.contains("deadline"));
        let late = QueryControl::new(Instant::now() + Duration::from_millis(25));
        assert!(r
            .read_snapshot_controlled(&late, |_| {
                thread::sleep(Duration::from_millis(35));
                Ok(42)
            })
            .unwrap_err()
            .contains("deadline"));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: atto_index::Result<()> =
                r.read_snapshot_controlled(&token(), |_| panic!("intentional unwind"));
        }))
        .is_err());
        assert!(r.conn.is_autocommit());
        c.cancel();
        status(&r, &token()).unwrap();
        assert_eq!(gate().active, 0);
        assert_eq!(gate().waiting, 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
