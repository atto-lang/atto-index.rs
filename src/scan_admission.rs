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
    cap: usize,
    feedback: Feedback,
    active: usize,
    waiting: VecDeque<u64>,
    next: u64,
    max_wait: Duration,
    last_wait: Duration,
    last_store: Option<String>,
    recovered_on_drain: bool,
}

struct Gate {
    adaptive: bool,
    drain: bool,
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
            adaptive: false,
            drain: false,
            state: Mutex::new(State {
                cap: limit,
                ..State::default()
            }),
            changed: Condvar::new(),
        }
    }

    fn enter(&self, wait: Duration) -> Result<Permit<'_>> {
        let start = Instant::now();
        let mut state = self
            .state
            .lock()
            .map_err(|_| "scan admission unavailable")?;
        crate::query_budget::check()?;
        if state.active < state.cap && state.waiting.is_empty() {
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
            let control = crate::query_budget::check();
            if remaining.is_zero() || control.is_err() {
                state.waiting.retain(|&id| id != ticket);
                self.changed.notify_all();
                control?;
                state.max_wait = state.max_wait.max(start.elapsed());
                return Err("analytical queue timeout".into());
            }
            if state.waiting.front() == Some(&ticket) && state.active < state.cap {
                state.max_wait = state.max_wait.max(start.elapsed());
                state.waiting.pop_front();
                state.active += 1;
                // A second slot may have opened before the head woke up.
                self.changed.notify_all();
                return Ok(Permit(self));
            }
            state = self
                .changed
                .wait_timeout(state, crate::query_budget::wait_slice(remaining))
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
    match configured() {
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

const WINDOW: usize = 32;

#[derive(Default)]
struct Feedback {
    samples: [Duration; WINDOW],
    used: usize,
    sampling: bool,
    clean: u8,
    windows: u64,
    p95: Duration,
    last_p95: Duration,
    pending: Option<u32>,
}

impl Feedback {
    // Only one writer samples SQLite at a time. Other writers proceed normally.
    fn record(&mut self, elapsed: Duration) -> bool {
        if self.sampling {
            return false;
        }
        self.samples[self.used] = elapsed;
        self.used += 1;
        if self.used < WINDOW {
            return false;
        }
        self.samples.sort_unstable();
        self.p95 = self.samples[(WINDOW * 95).div_ceil(100) - 1];
        self.used = 0;
        self.sampling = true;
        true
    }

    fn finish(&mut self, pending: Option<u32>, current: usize, ceiling: usize) -> usize {
        self.sampling = false;
        self.pending = pending;
        self.last_p95 = self.p95;
        self.windows = self.windows.saturating_add(1);
        if self.p95 >= Duration::from_millis(5) || pending.map_or(true, |n| n >= 1024) {
            self.clean = 0;
            return (current / 2).max(1);
        }
        if self.p95 <= Duration::from_millis(2) && pending == Some(0) {
            self.clean += 1;
            if self.clean == 3 {
                self.clean = 0;
                return (current + 1).min(ceiling);
            }
        } else {
            self.clean = 0;
        }
        current
    }
}

/// A process-wide snapshot, with no SQLite operations or queue admission.
#[derive(Debug, Clone, Copy)]
pub struct ScanStatus {
    pub ceiling: usize,
    pub effective_limit: usize,
    pub active: usize,
    pub waiting: usize,
    pub adaptive: bool,
    pub drain_enabled: bool,
    pub last_queue_wait_max: Duration,
    pub recovered_on_drain: bool,
    pub completed_windows: u64,
    pub commit_p95: Option<Duration>,
    pub pending_frames: Option<u32>,
}

fn configured() -> &'static Result<Option<Gate>> {
    GATE.get_or_init(|| {
        let mut gate = parse(std::env::var_os("ATTO_INDEX_SCAN_LIMIT"))?;
        match std::env::var_os("ATTO_INDEX_SCAN_ADAPTIVE").as_deref() {
            None => (),
            Some(v) if v == "0" => (),
            Some(v) if v == "1" || v == "drain" => {
                let configured = gate
                    .as_mut()
                    .ok_or("adaptive admission requires ATTO_INDEX_SCAN_LIMIT")?;
                configured.adaptive = true;
                configured.drain = v == "drain";
            }
            _ => return Err("ATTO_INDEX_SCAN_ADAPTIVE must be 0, 1 or drain".into()),
        }
        Ok(gate)
    })
}

pub fn scan_status() -> Result<Option<ScanStatus>> {
    let Some(g) = configured().as_ref().map_err(Clone::clone)? else {
        return Ok(None);
    };
    let s = g.state.lock().map_err(|_| "scan admission unavailable")?;
    Ok(Some(ScanStatus {
        ceiling: g.limit,
        effective_limit: s.cap,
        active: s.active,
        waiting: s.waiting.len(),
        adaptive: g.adaptive,
        drain_enabled: g.drain,
        last_queue_wait_max: s.last_wait,
        recovered_on_drain: s.recovered_on_drain,
        completed_windows: s.feedback.windows,
        commit_p95: (s.feedback.windows != 0).then_some(s.feedback.last_p95),
        pending_frames: s.feedback.pending,
    }))
}

pub(crate) struct WriteSample {
    gate: &'static Gate,
    before: u64,
}

impl WriteSample {
    pub(crate) fn begin(tx: &rusqlite::Transaction<'_>) -> Option<Self> {
        let Ok(Some(gate)) = configured() else {
            return None;
        };
        if !gate.adaptive || tx.path()?.is_empty() {
            return None;
        }
        Some(Self {
            gate,
            before: tx.total_changes(),
        })
    }

    pub(crate) fn commit(sample: Option<Self>, tx: rusqlite::Transaction<'_>) -> Result<Committed> {
        let sample = sample.filter(|s| s.before != tx.total_changes());
        let start = sample.as_ref().map(|_| Instant::now());
        tx.commit().map_err(crate::err)?;
        Ok(Committed(
            sample.zip(start).map(|(s, t)| (s.gate, t.elapsed())),
        ))
    }
}

#[must_use]
pub(crate) struct Committed(Option<(&'static Gate, Duration)>);

impl Committed {
    pub(crate) fn observe(self, store: &crate::store::Store) {
        if let Some((gate, elapsed)) = self.0 {
            gate.observe(elapsed, store.conn.path(), || {
                store.checkpoint_passive().ok().and_then(|c| c.pending())
            });
        }
    }
}

impl State {
    fn complete_window(&mut self, gate: &Gate, path: Option<&str>, pending: Option<u32>) {
        let prev = self.cap;
        self.last_wait = std::mem::take(&mut self.max_wait);
        // Only a measured decline on the same database path can accelerate
        // recovery. Never infer a decline from a failed or busy checkpoint.
        let fast = Duration::from_millis(2);
        self.recovered_on_drain = gate.drain
            && prev < gate.limit
            && self.last_wait >= Duration::from_millis(50)
            && path.is_some_and(|p| !p.is_empty() && self.last_store.as_deref() == Some(p))
            && self.feedback.last_p95 <= fast
            && self.feedback.p95 <= fast
            && matches!((self.feedback.pending,pending),
                 (Some(old),Some(now)) if old<1024 && now<=512 && now<old);
        if gate.drain && self.last_store.as_deref() != path {
            self.last_store = path.map(str::to_owned);
            self.feedback.clean = 0;
        }
        self.cap = self.feedback.finish(pending, prev, gate.limit);
        if self.recovered_on_drain {
            self.cap = prev + 1;
            self.feedback.clean = 0;
        }
    }
}

impl Gate {
    fn observe(
        &self,
        elapsed: Duration,
        path: Option<&str>,
        checkpoint: impl FnOnce() -> Option<u32>,
    ) {
        {
            let Ok(mut s) = self.state.lock() else { return };
            if !s.feedback.record(elapsed) {
                return;
            }
        }
        // No queue mutex and no write transaction during checkpoint I/O.
        let pending = checkpoint();
        let Ok(mut s) = self.state.lock() else { return };
        let prev = s.cap;
        s.complete_window(self, path, pending);
        if s.cap > prev {
            self.changed.notify_all();
        }
    }
}

#[cfg(test)]
mod adaptive_tests {
    use super::*;

    fn window(g: &Gate, slow: usize, pending: Option<u32>) -> usize {
        let mut checkpoints = 0;
        for i in 0..WINDOW {
            g.observe(
                Duration::from_millis(if i < slow { 5 } else { 2 }),
                Some("test"),
                || {
                    checkpoints += 1;
                    // The callback must run without the mutex, and a concurrent
                    // writer skips this window instead of starting a checkpoint.
                    assert!(g.state.try_lock().is_ok());
                    g.observe(Duration::ZERO, Some("test"), || {
                        panic!("overlapping sample")
                    });
                    pending
                },
            );
        }
        assert_eq!(checkpoints, 1);
        g.state.lock().unwrap().cap
    }

    #[test]
    fn nearest_rank_and_hysteresis() {
        let g = Gate::new(8);
        assert_eq!(window(&g, 1, Some(0)), 8);
        assert_eq!(window(&g, 2, Some(0)), 4);
        assert_eq!(window(&g, 0, Some(1023)), 4);
        assert_eq!(window(&g, 0, Some(1024)), 2);
        assert_eq!(window(&g, 0, None), 1);
        assert_eq!(window(&g, 0, None), 1);
        for _ in 0..2 {
            assert_eq!(window(&g, 0, Some(0)), 1);
        }
        assert_eq!(window(&g, 0, Some(1)), 1);
        for cap in 1..8 {
            for _ in 0..2 {
                assert_eq!(window(&g, 0, Some(0)), cap);
            }
            assert_eq!(window(&g, 0, Some(0)), cap + 1);
        }
        for _ in 0..4 {
            assert_eq!(window(&g, 0, Some(0)), 8);
        }
    }

    #[test]
    fn recovery_distance_matches_every_cap_and_streak() {
        for ceiling in 1..=64 {
            for cap in 1..=ceiling {
                for clean in 0..3u8 {
                    let mut f = Feedback {
                        clean,
                        p95: Duration::from_millis(2),
                        ..Default::default()
                    };
                    let remaining =
                        |c: usize, n: u8| (3usize * (ceiling - c)).saturating_sub(n as usize);
                    let next = f.finish(Some(0), cap, ceiling);
                    assert_eq!(
                        remaining(next, f.clean),
                        remaining(cap, clean).saturating_sub(1)
                    );
                    assert!(next <= ceiling && next >= cap);
                }
            }
        }
    }

    #[test]
    fn demand_and_two_fast_samples_required_for_drain_recovery() {
        for (old, now, first, second, wait, same, enabled, grow) in [
            (Some(513), Some(512), 2, 2, 50, true, true, true),
            (Some(1), Some(0), 2, 2, 50, true, true, true),
            (Some(512), Some(512), 2, 2, 50, true, true, false),
            (Some(1024), Some(0), 2, 2, 50, true, true, false),
            (Some(514), Some(513), 2, 2, 50, true, true, false),
            (None, Some(0), 2, 2, 50, true, true, false),
            (Some(1), None, 2, 2, 50, true, true, false),
            (Some(8), Some(9), 2, 2, 50, true, true, false),
            (Some(8), Some(0), 3, 2, 50, true, true, false),
            (Some(8), Some(0), 2, 3, 50, true, true, false),
            (Some(8), Some(0), 2, 2, 49, true, true, false),
            (Some(8), Some(0), 2, 2, 50, false, true, false),
            (Some(8), Some(0), 2, 2, 50, true, false, false),
        ] {
            let mut g = Gate::new(4);
            g.drain = enabled;
            let mut s = State {
                cap: 1,
                ..Default::default()
            };
            s.feedback.p95 = Duration::from_millis(first);
            s.complete_window(&g, Some("a"), old);
            s.max_wait = Duration::from_millis(wait);
            s.feedback.p95 = Duration::from_millis(second);
            s.complete_window(&g, Some(if same { "a" } else { "b" }), now);
            assert_eq!(s.recovered_on_drain, grow);
            assert_eq!(s.cap, 1 + usize::from(grow));
            assert_eq!(s.max_wait, Duration::ZERO);
            assert_eq!(s.last_wait, Duration::from_millis(wait));
            s.complete_window(&g, Some("a"), Some(1024));
            assert_eq!(s.cap, 1);
            assert!(!s.recovered_on_drain);
        }
    }

    #[test]
    fn tightening_drains_existing_permits() {
        let g = Gate::new(2);
        let a = g.enter(WAIT).unwrap();
        let b = g.enter(WAIT).unwrap();
        assert_eq!(window(&g, 0, Some(1024)), 1);
        assert_eq!(g.state.lock().unwrap().active, 2);
        drop(a);
        assert!(g.enter(Duration::ZERO).is_err());
        drop(b);
        assert!(g.enter(Duration::ZERO).is_ok());
    }
}
