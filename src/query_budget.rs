//! Host-side SQLite query budget. Never linked to instrumented guests.
use rusqlite::Connection;
use std::time::{Duration, Instant};

use std::cell::RefCell;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// One absolute deadline and shared, one-way cancellation signal per host request.
#[derive(Clone, Debug)]
pub struct QueryControl {
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
}

impl QueryControl {
    pub fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn check(&self) -> crate::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("index query cancelled".into());
        }
        if Instant::now() >= self.deadline {
            return Err("index query deadline exceeded".into());
        }
        Ok(())
    }
    fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }
}

// Dispatch, AQL adapters and SQLite hooks run synchronously on the calling thread.
// Only the signal crosses threads. No connection or interrupt handle is retained.
thread_local! {
    static CURRENT: RefCell<Option<(usize,QueryControl)>> = const {RefCell::new(None)};
}

pub(crate) fn check() -> crate::Result<()> {
    CURRENT.with(|v| match v.borrow().as_ref() {
        Some((_, c)) => c.check(),
        None => Ok(()),
    })
}
pub(crate) fn wait_slice(remaining: Duration) -> Duration {
    CURRENT.with(|v| match v.borrow().as_ref() {
        Some((_, c)) => remaining
            .min(Duration::from_millis(10))
            .min(c.deadline.saturating_duration_since(Instant::now())),
        None => remaining,
    })
}

fn restore(conn: &Connection) {
    let owner = conn as *const Connection as usize;
    let control = CURRENT.with(|v| {
        v.borrow()
            .as_ref()
            .filter(|(id, _)| *id == owner)
            .map(|(_, c)| c.clone())
    });
    if let Some(c) = control {
        conn.progress_handler(1000, Some(move || c.stopped()));
    } else {
        conn.progress_handler(0, None::<fn() -> bool>);
    }
}

struct Scope<'a>(&'a Connection);
impl Drop for Scope<'_> {
    fn drop(&mut self) {
        CURRENT.with(|v| {
            v.borrow_mut().take();
        });
        self.0.progress_handler(0, None::<fn() -> bool>);
    }
}

pub(crate) fn controlled<T>(
    conn: &Connection,
    control: &QueryControl,
    query: impl FnOnce() -> crate::Result<T>,
) -> crate::Result<T> {
    control.check()?;
    CURRENT.with(|v| {
        let mut slot = v.borrow_mut();
        if slot.is_some() {
            return Err("nested controlled query");
        }
        *slot = Some((conn as *const Connection as usize, control.clone()));
        Ok(())
    })?;
    let _scope = Scope(conn);
    restore(conn);
    let result = query();
    control.check()?;
    result
}

struct Reset<'a>(&'a Connection);
impl Drop for Reset<'_> {
    fn drop(&mut self) {
        restore(self.0);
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
    let control = CURRENT.with(|v| v.borrow().as_ref().map(|(_, c)| c.clone()));
    conn.progress_handler(
        1000,
        Some(move || {
            left = left.saturating_sub(1);
            left == 0
                || start.elapsed() >= time
                || control.as_ref().is_some_and(QueryControl::stopped)
        }),
    );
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
        assert!(
            matches!(result, Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::OperationInterrupted)
        );
        let sum = conn.query_row(
            "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<10000) SELECT SUM(x) FROM n",
            [], |r| r.get::<_, i64>(0),
        ).unwrap();
        assert_eq!(sum, 50_005_000);
    }

    #[test]
    fn removes_progress_hook_after_success() {
        let conn = Connection::open_in_memory().unwrap();
        let result = run(&conn, 1, Duration::ZERO, || {
            conn.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
        });
        assert_eq!(result.unwrap(), 1);
        assert_unbudgeted_query(&conn);
    }

    #[test]
    fn removes_progress_hook_after_early_error() {
        let conn = Connection::open_in_memory().unwrap();
        let result: Result<(), &str> = run(&conn, 1, Duration::ZERO, || Err("early error"));
        assert_eq!(result, Err("early error"));
        assert_unbudgeted_query(&conn);
    }

    #[test]
    fn removes_progress_hook_after_unwind() {
        let conn = Connection::open_in_memory().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: Result<(), ()> = run(&conn, 1, Duration::ZERO, || {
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
