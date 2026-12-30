//! Opt-in, process-wide admission for analytical MCP and AQL reads.
//! A permit is acquired before opening the snapshot. Writers never acquire one.
use crate::Result;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const QUEUE: usize = 64;
const WAIT: Duration = Duration::from_millis(250);
static GATE: OnceLock<Result<Option<Gate>>> = OnceLock::new();

#[derive(Default)]
struct State {
    active: usize,
    waiting: VecDeque<u64>,
    next: u64,
}

struct Gate {
    limit: usize,
    state: Mutex<State>,
    changed: Condvar,
}

pub(crate) struct Permit<'a>(&'a Gate);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active -= 1;
        self.0.changed.notify_all();
    }
}

impl Gate {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    fn enter(&self, wait: Duration) -> Result<Permit<'_>> {
        let start = Instant::now();
        let mut state = self
            .state
            .lock()
            .map_err(|_| "scan admission unavailable")?;
        if state.active < self.limit && state.waiting.is_empty() {
            state.active += 1;
            return Ok(Permit(self));
        }
        if state.waiting.len() >= QUEUE {
            return Err("analytical queue full".into());
        }
        let ticket = state.next;
        state.next = ticket.checked_add(1).ok_or("scan tickets exhausted")?;
        state.waiting.push_back(ticket);
        loop {
            let remaining = wait.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                state.waiting.retain(|&id| id != ticket);
                self.changed.notify_all();
                return Err("analytical queue timeout".into());
            }
            if state.waiting.front() == Some(&ticket) && state.active < self.limit {
                state.waiting.pop_front();
                state.active += 1;
                // A second slot may have opened before the head woke up.
                self.changed.notify_all();
                return Ok(Permit(self));
            }
            state = self
                .changed
                .wait_timeout(state, remaining)
                .map_err(|_| "scan admission unavailable")?
                .0;
        }
    }
}

fn parse(raw: Option<std::ffi::OsString>) -> Result<Option<Gate>> {
    let Some(raw) = raw else { return Ok(None) };
    let limit = raw
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| (1..=64).contains(n))
        .ok_or("ATTO_INDEX_SCAN_LIMIT must be 1..64")?;
    Ok(Some(Gate::new(limit)))
}

pub(crate) fn admit() -> Result<Option<Permit<'static>>> {
    match GATE.get_or_init(|| parse(std::env::var_os("ATTO_INDEX_SCAN_LIMIT"))) {
        Ok(Some(gate)) => gate.enter(WAIT).map(Some),
        Ok(None) => Ok(None),
        Err(message) => Err(message.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn invalid_limits_fail_closed() {
        assert!(parse(None).unwrap().is_none());
        for bad in ["", "0", "65", "-1", " 2", "2.0"] {
            assert!(parse(Some(bad.into())).is_err());
        }
        assert_eq!(parse(Some("2".into())).unwrap().unwrap().limit, 2);
    }

    #[test]
    fn timeout_and_unwind_return_capacity() {
        let g = Gate::new(1);
        let held = g.enter(WAIT).unwrap();
        assert_eq!(
            g.enter(Duration::ZERO).err().unwrap(),
            "analytical queue timeout"
        );
        assert!(g.state.lock().unwrap().waiting.is_empty());
        drop(held);
        let _ = std::panic::catch_unwind(|| {
            let _guard = g.enter(WAIT).unwrap();
            panic!("injected");
        });
        assert!(g.enter(Duration::ZERO).is_ok());
    }

    #[test]
    fn bounded_fifo_never_barges() {
        let g = Gate::new(1);
        let held = g.enter(WAIT).unwrap();
        let (send, recv) = mpsc::channel();
        thread::scope(|scope| {
            for i in 0..4 {
                let send = send.clone();
                let gate = &g;
                scope.spawn(move || {
                    let _guard = gate.enter(Duration::from_secs(30)).unwrap();
                    send.send(i).unwrap();
                });
                let start = Instant::now();
                while g.state.lock().unwrap().waiting.len() != i + 1 {
                    assert!(start.elapsed() < Duration::from_secs(10));
                    thread::yield_now();
                }
            }
            drop(held);
            drop(send);
            assert_eq!(recv.iter().collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        });
        let mut state = g.state.lock().unwrap();
        assert_eq!(state.active, 0);
        state.waiting.extend(0..QUEUE as u64);
        drop(state);
        assert_eq!(g.enter(WAIT).err().unwrap(), "analytical queue full");
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;
    use crate::store::Store;
    use serde_json::json;

    #[test]
    fn leaf_only_and_writer_bypass() {
        // Isolate OnceLock and environment from the other parallel test cases.
        const CHILD: &str = "ATTO_INDEX_TEST_SCAN_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "scan_admission::dispatch_tests::leaf_only_and_writer_bypass",
                ])
                .env(CHILD, "1")
                .env("ATTO_INDEX_SCAN_LIMIT", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let mut store = Store::open_memory().unwrap();
        let permit = admit().unwrap().unwrap();
        let call =
            |name: &str, args: serde_json::Value| crate::mcp::call_tool(&store, None, name, &args);
        assert_eq!(
            call("atto_index_status", json!({})).unwrap_err(),
            "analytical queue timeout"
        );
        assert!(store.conn.is_autocommit());
        assert!(call("atto_index_agent_profile", json!({})).is_ok());
        let unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        crate::ingest::replace_unit(&mut store, &unit, None, 0, 0).unwrap();
        assert_eq!(store.generation().unwrap(), 1);
        drop(permit);
        let call =
            |name: &str, args: serde_json::Value| crate::mcp::call_tool(&store, None, name, &args);
        assert!(call("atto_index_references", json!({})).is_err());
        call("atto_index_status", json!({})).unwrap();
        call("atto_query", json!({"query":"FROM index.manifest"})).unwrap();
        assert!(store.conn.is_autocommit());
    }
}
