//! Host-side SQLite query budget. Never linked to instrumented guests.
use rusqlite::Connection;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

struct Reset<'a>(&'a Connection);
impl Drop for Reset<'_> {
    fn drop(&mut self) {
        self.0.progress_handler(0, None::<fn() -> bool>);
    }
}

/// Owns the progress hook for this synchronous, non-reentrant query.
/// A VM budget is not a process-wide CPU or memory bound. SQLite busy
/// waits and Rust graph materialization require independent controls.
pub(crate) fn run<T, E>(
    conn: &Connection,
    ticks: u32,
    time: Duration,
    query: impl FnOnce() -> Result<T, E>,
) -> (Result<T, E>, bool) {
    let start = Instant::now();
    let mut left = ticks;
    let interrupted = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&interrupted);
    conn.progress_handler(1000, Some(move || {
        left = left.saturating_sub(1);
        let stop = left == 0 || start.elapsed() >= time;
        if stop {
            signal.store(true, Ordering::Relaxed);
        }
        stop
    }));
    let _reset = Reset(conn);
    let result = query();
    // A caller may have swallowed an interrupted statement. Do not mistake
    // that for a successful, complete query. Also reject late completion.
    let exhausted = interrupted.load(Ordering::Relaxed) || start.elapsed() >= time;
    (result, exhausted)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupts_expensive_query_and_restores_connection() {
        let conn = Connection::open_in_memory().unwrap();
        let (result, exhausted) = run(&conn, 2, Duration::from_secs(10), || {
            conn.query_row(
                "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000) SELECT SUM(x) FROM n",
                [], |r| r.get::<_, i64>(0),
            )
        });
        assert!(exhausted);
        assert!(matches!(result, Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::OperationInterrupted));
        let sum = conn.query_row(
            "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<10000) SELECT SUM(x) FROM n",
            [], |r| r.get::<_, i64>(0),
        ).unwrap();
        assert_eq!(sum, 50_005_000);
    }
    #[test]
    fn swallowed_sql_interruption_is_sticky() {
        let conn = Connection::open_in_memory().unwrap();
        let (result, exhausted) = run(&conn, 1, Duration::from_secs(10), || {
            let ignored = conn.query_row(
                "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000) SELECT SUM(x) FROM n",
                [], |r| r.get::<_, i64>(0),
            );
            assert!(ignored.is_err());
            Ok::<_, rusqlite::Error>(42)
        });
        assert_eq!(result.unwrap(), 42);
        assert!(exhausted);
        assert_eq!(conn.query_row("SELECT 7", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
    }

    #[test]
    fn late_completion_is_not_qualified() {
        let conn = Connection::open_in_memory().unwrap();
        let (result, exhausted) = run(&conn, 2000, Duration::ZERO, || Ok::<_, ()>(42));
        assert_eq!(result.unwrap(), 42);
        assert!(exhausted);
    }

    #[test]
    fn removes_progress_hook_after_success() {
        let conn = Connection::open_in_memory().unwrap();
        let (result, exhausted) = run(&conn, 1, Duration::from_secs(10), || {
            conn.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
        });
        assert_eq!(result.unwrap(), 1);
        assert!(!exhausted);
        assert_unbudgeted_query(&conn);
    }

    #[test]
    fn removes_progress_hook_after_early_error() {
        let conn = Connection::open_in_memory().unwrap();
        let (result, _): (Result<(), &str>, bool) = run(&conn, 1, Duration::ZERO, || Err("early error"));
        assert_eq!(result, Err("early error"));
        assert_unbudgeted_query(&conn);
    }

    #[test]
    fn removes_progress_hook_after_unwind() {
        let conn = Connection::open_in_memory().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: (Result<(), ()>, bool) = run(&conn, 1, Duration::ZERO, || {
                panic!("deliberate query closure unwind");
            });
        }));
        assert!(result.is_err());
        assert_unbudgeted_query(&conn);
    }

    fn assert_unbudgeted_query(conn: &Connection) {
        let sum: i64 = conn.query_row(
            "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<10000) SELECT SUM(x) FROM n",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(sum, 50_005_000);
    }
}
