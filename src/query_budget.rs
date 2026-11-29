//! Host-side SQLite query budget. Never linked to instrumented guests.
use rusqlite::Connection;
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
) -> Result<T, E> {
    let start = Instant::now();
    let mut left = ticks;
    conn.progress_handler(1000, Some(move || {
        left = left.saturating_sub(1);
        left == 0 || start.elapsed() >= time
    }));
    let _reset = Reset(conn);
    query()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupts_expensive_query_and_restores_connection() {
        let conn = Connection::open_in_memory().unwrap();
        let result = run(&conn, 2, Duration::from_secs(10), || {
            conn.query_row(
                "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000) SELECT SUM(x) FROM n",
                [], |r| r.get::<_, i64>(0),
            )
        });
        assert!(matches!(result, Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::OperationInterrupted));
        let sum = conn.query_row(
            "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<10000) SELECT SUM(x) FROM n",
            [], |r| r.get::<_, i64>(0),
        ).unwrap();
        assert_eq!(sum, 50_005_000);
    }
}
