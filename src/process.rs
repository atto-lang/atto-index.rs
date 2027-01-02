//! Bounded subprocess execution for host-only Git/compiler calls.
//!
//! Compiler and Git output is drained concurrently so a child can never block
//! on a full pipe, but only a fixed prefix of stdout/stderr is retained. A wall
//! clock timeout kills the child and fails closed. stdin is always null so a
//! child cannot block waiting for terminal input.
//!
//! [`Capture`] says whether a stream was captured whole. If not, it says why:
//! output over the limit and output that did not end in time are different
//! problems, and need different answers from the person who reads the error.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{err, Result};

/// How long to wait for a pipe to end after the child exits. Usually the pipe
/// has ended already, and this costs nothing. Two things can make it late: the
/// reader thread has not been scheduled yet (a busy machine), or a descendant
/// inherited the pipe and still holds it. Nothing here can tell them apart, so
/// the wait is long enough for the first and bounded because of the second.
#[derive(Clone, Copy)]
struct Grace {
    /// Longest silence. It starts again whenever data arrives.
    idle: Duration,
    /// Longest wait in all, for a descendant that never stops writing.
    total: Duration,
}

const PIPE_GRACE: Grace = Grace {
    idle: Duration::from_secs(10),
    total: Duration::from_secs(60),
};

pub const COMPILER_TIMEOUT: Duration = Duration::from_secs(300);
pub const GIT_TIMEOUT: Duration = Duration::from_secs(120);
pub const STDERR_LIMIT: usize = 64 * 1024;
pub const DEFAULT_STDOUT_LIMIT: usize = 64 * 1024 * 1024;

/// How much of one output stream was captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capture {
    /// All of it.
    Complete,
    /// Only the first `limit` bytes: the command wrote more.
    TooLarge { limit: usize },
    /// Only what arrived by `waited` after the command exited, when the stream
    /// had still not ended.
    Late { waited: Duration },
    /// Only what arrived before reading failed.
    Failed(String),
}

impl Capture {
    /// Why the stream is incomplete, worded to follow the command's name.
    pub fn problem(&self) -> Option<String> {
        match self {
            Capture::Complete => None,
            Capture::TooLarge { limit } => Some(format!("output exceeded {limit} bytes")),
            Capture::Late { waited } => Some(format!(
                "output was still incomplete {:.1}s after the command exited (the machine may be overloaded, or a background process may hold the output open)",
                waited.as_secs_f64()
            )),
            Capture::Failed(e) => Some(format!("output could not be read: {e}")),
        }
    }
}

/// `stdout` and `stderr` hold a prefix only, unless the matching [`Capture`] is
/// `Complete`.
pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_capture: Capture,
    pub stderr_capture: Capture,
}

impl Output {
    pub fn stderr_lossy(&self) -> String {
        let mut s = String::from_utf8_lossy(&self.stderr).trim().to_string();
        let note = match &self.stderr_capture {
            Capture::Complete => return s,
            Capture::TooLarge { .. } => "[stderr truncated]",
            Capture::Late { .. } => "[stderr not collected in time]",
            Capture::Failed(_) => "[stderr could not be read]",
        };
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(note);
        s
    }

    pub fn stdout_string(&self) -> Result<String> {
        if let Some(problem) = self.stdout_capture.problem() {
            return Err(format!("command {problem}"));
        }
        String::from_utf8(self.stdout.clone()).map_err(err)
    }
}

struct Progress {
    kept: Vec<u8>,
    over_limit: bool,
    last_read: Instant,
    /// Set once, when the stream ends: the read error, if that is what ended it.
    ended: Option<Option<String>>,
    /// Nobody will collect this any more. Keep draining, so that a descendant
    /// is not blocked or killed, but keep nothing.
    abandoned: bool,
}

/// One stream, being read by its own thread.
struct Drain {
    shared: Arc<(Mutex<Progress>, Condvar)>,
    limit: usize,
}

impl Drop for Drain {
    fn drop(&mut self) {
        let mut p = lock(&self.shared.0);
        p.abandoned = true;
        p.kept = Vec::new();
    }
}

fn lock(progress: &Mutex<Progress>) -> MutexGuard<'_, Progress> {
    progress.lock().unwrap_or_else(PoisonError::into_inner)
}

fn drain(mut reader: impl Read + Send + 'static, limit: usize) -> Drain {
    let shared = Arc::new((
        Mutex::new(Progress {
            kept: Vec::new(),
            over_limit: false,
            last_read: Instant::now(),
            ended: None,
            abandoned: false,
        }),
        Condvar::new(),
    ));
    let writer = Arc::clone(&shared);
    std::thread::spawn(move || {
        let (progress, changed) = &*writer;
        let mut chunk = [0u8; 8192];
        let error = loop {
            match reader.read(&mut chunk) {
                Ok(0) => break None,
                Ok(n) => {
                    let mut p = lock(progress);
                    p.last_read = Instant::now();
                    if !p.abandoned {
                        let room = limit.saturating_sub(p.kept.len());
                        p.over_limit |= n > room;
                        p.kept.extend_from_slice(&chunk[..n.min(room)]);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => break Some(e.to_string()),
            }
        };
        lock(progress).ended = Some(error);
        changed.notify_all();
    });
    Drain { shared, limit }
}

/// When to stop waiting for a stream that has not ended.
fn give_up_at(exited: Instant, last_read: Instant, grace: Grace) -> Instant {
    (last_read.max(exited) + grace.idle).min(exited + grace.total)
}

/// Take what `drain` captured, waiting up to `grace` after `exited` for the
/// stream to end.
fn collect(drain: Option<Drain>, exited: Instant, grace: Grace) -> (Vec<u8>, Capture) {
    let Some(drain) = drain else {
        return (Vec::new(), Capture::Complete);
    };
    let (progress, changed) = &*drain.shared;
    let mut p = lock(progress);
    // Look at `ended` before the clock: this thread may be the late one.
    while p.ended.is_none() {
        let left = give_up_at(exited, p.last_read, grace).saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        p = changed
            .wait_timeout(p, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    // Over the limit stays over the limit, however the stream ends.
    let capture = match p.ended.take() {
        _ if p.over_limit => Capture::TooLarge { limit: drain.limit },
        Some(None) => Capture::Complete,
        Some(Some(e)) => Capture::Failed(e),
        None => Capture::Late {
            waited: exited.elapsed(),
        },
    };
    (std::mem::take(&mut p.kept), capture)
}

/// Run `cmd`, capturing at most `stdout_limit` bytes when `Some` (otherwise
/// stdout is discarded) and at most `stderr_limit` bytes of stderr.
pub fn run_bounded(
    cmd: &mut Command,
    timeout: Duration,
    stdout_limit: Option<usize>,
    stderr_limit: usize,
) -> Result<Output> {
    run_bounded_from(cmd, Stdio::null(), timeout, stdout_limit, stderr_limit)
}

/// As [`run_bounded`], reading stdin from a file the caller opened, which ends
/// by itself like `/dev/null` does.
pub(crate) fn run_bounded_from(
    cmd: &mut Command,
    stdin: Stdio,
    timeout: Duration,
    stdout_limit: Option<usize>,
    stderr_limit: usize,
) -> Result<Output> {
    cmd.stdin(stdin);
    match stdout_limit {
        Some(_) => {
            cmd.stdout(Stdio::piped());
        }
        None => {
            cmd.stdout(Stdio::null());
        }
    }
    cmd.stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(err)?;
    let stdout_reader = child
        .stdout
        .take()
        .map(|r| drain(r, stdout_limit.unwrap_or(0)));
    let stderr_reader = child.stderr.take().map(|r| drain(r, stderr_limit));
    let deadline = Instant::now().checked_add(timeout);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("command timed out after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err(e));
            }
        }
    };
    let exited = Instant::now();
    let (stdout, stdout_capture) = collect(stdout_reader, exited, PIPE_GRACE);
    let (stderr, stderr_capture) = collect(stderr_reader, exited, PIPE_GRACE);
    Ok(Output {
        code: status.code(),
        stdout,
        stderr,
        stdout_capture,
        stderr_capture,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd
    }

    /// For commands that end by themselves. Only a hang reaches it.
    const HANG: Duration = Duration::from_secs(120);

    const SHORT: Grace = Grace {
        idle: Duration::from_millis(50),
        total: Duration::from_millis(200),
    };

    /// A pipe under the test's control: it blocks until something is sent, and
    /// ends when the sender is dropped.
    struct Pipe(std::sync::mpsc::Receiver<std::io::Result<&'static [u8]>>);

    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.recv() {
                Err(_) => Ok(0),
                Ok(Err(e)) => Err(e),
                Ok(Ok(data)) => {
                    buf[..data.len()].copy_from_slice(data);
                    Ok(data.len())
                }
            }
        }
    }

    type Sender = std::sync::mpsc::Sender<std::io::Result<&'static [u8]>>;

    fn pipe(limit: usize) -> (Sender, Drain) {
        let (tx, rx) = std::sync::mpsc::channel();
        (tx, drain(Pipe(rx), limit))
    }

    #[cfg(unix)]
    #[test]
    fn captures_bounded_prefix_and_drains_large_output() {
        let out = run_bounded(
            &mut sh("printf abcdef; printf 123456 >&2"),
            HANG,
            Some(4),
            STDERR_LIMIT,
        )
        .unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout, b"abcd");
        assert_eq!(out.stdout_capture, Capture::TooLarge { limit: 4 });
        let e = out.stdout_string().unwrap_err();
        assert!(e.contains("exceeded 4 bytes"), "{e}");
        assert_eq!(out.stderr, b"123456");
        assert_eq!(out.stderr_capture, Capture::Complete);

        // Far more than a pipe holds, so the writer only finishes, and only
        // exits with 0, if everything past the limit is read too.
        let out = run_bounded(&mut sh("head -c 1000000 /dev/zero"), HANG, Some(128), 16).unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout.len(), 128);
        assert_eq!(out.stdout_capture, Capture::TooLarge { limit: 128 });
    }

    #[test]
    fn output_of_exactly_the_limit_is_complete() {
        let (tx, d) = pipe(4);
        tx.send(Ok(b"abcd")).unwrap();
        drop(tx);
        let got = collect(Some(d), Instant::now(), PIPE_GRACE);
        assert_eq!(got, (b"abcd".to_vec(), Capture::Complete));
    }

    #[test]
    fn a_late_reader_loses_nothing() {
        let (tx, d) = pipe(64);
        let exited = Instant::now();
        // The reader gets its data only after the 500 ms that used to be the
        // whole wait.
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            tx.send(Ok(b"late")).unwrap();
        });
        let got = collect(Some(d), exited, PIPE_GRACE);
        assert_eq!(got, (b"late".to_vec(), Capture::Complete));
        late.join().unwrap();
    }

    #[test]
    fn a_finished_reader_is_used_even_when_the_collector_is_late() {
        let (tx, d) = pipe(64);
        tx.send(Ok(b"done")).unwrap();
        drop(tx);
        while lock(&d.shared.0).ended.is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let exited = Instant::now();
        std::thread::sleep(SHORT.total * 2);
        let got = collect(Some(d), exited, SHORT);
        assert_eq!(got, (b"done".to_vec(), Capture::Complete));
    }

    #[test]
    fn a_pipe_that_never_ends_is_late_and_not_too_large() {
        let (tx, d) = pipe(64);
        tx.send(Ok(b"part")).unwrap();
        while lock(&d.shared.0).kept.is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let (kept, capture) = collect(Some(d), Instant::now(), SHORT);
        assert_eq!(kept, b"part");
        assert!(matches!(capture, Capture::Late { .. }), "{capture:?}");
        let out = Output {
            code: Some(0),
            stdout: kept.clone(),
            stderr: kept,
            stdout_capture: capture.clone(),
            stderr_capture: capture,
        };
        let e = out.stdout_string().unwrap_err();
        assert!(e.contains("still incomplete"), "{e}");
        assert!(!e.contains("exceeded"), "{e}");
        assert_eq!(out.stderr_lossy(), "part [stderr not collected in time]");
        drop(tx);
    }

    #[test]
    fn a_read_error_is_reported_as_one() {
        let (tx, d) = pipe(64);
        tx.send(Ok(b"part")).unwrap();
        tx.send(Err(std::io::Error::other("broken"))).unwrap();
        let (kept, capture) = collect(Some(d), Instant::now(), PIPE_GRACE);
        assert_eq!(kept, b"part");
        assert_eq!(capture, Capture::Failed("broken".into()));
    }

    #[test]
    fn arriving_data_extends_the_wait_up_to_the_total() {
        let exited = Instant::now();
        let s = Duration::from_secs;
        let grace = Grace {
            idle: s(10),
            total: s(60),
        };
        // Silence since before the exit counts from the exit.
        assert_eq!(give_up_at(exited + s(5), exited, grace), exited + s(15));
        assert_eq!(give_up_at(exited, exited + s(20), grace), exited + s(30));
        assert_eq!(give_up_at(exited, exited + s(55), grace), exited + s(60));
        assert_eq!(give_up_at(exited, exited + s(90), grace), exited + s(60));
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_child_and_null_stdin_gives_eof() {
        let start = Instant::now();
        let err = run_bounded(
            &mut sh("sleep 10"),
            Duration::from_millis(100),
            None,
            STDERR_LIMIT,
        )
        .err()
        .unwrap();
        assert!(err.contains("timed out"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(3));

        let out = run_bounded(
            &mut sh("cat"),
            Duration::from_secs(5),
            Some(16),
            STDERR_LIMIT,
        )
        .unwrap();
        assert_eq!(out.code, Some(0));
        assert!(out.stdout.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn output_of_a_descendant_that_ends_soon_is_kept() {
        let out = run_bounded(
            &mut sh("(sleep 1; printf late) & exit 0"),
            HANG,
            Some(64),
            STDERR_LIMIT,
        )
        .unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout_string().unwrap(), "late");
    }

    #[cfg(unix)]
    #[test]
    fn lingering_descendant_pipe_does_not_hang_caller() {
        // The shell exits immediately, but the background sleep keeps the
        // inherited stdout/stderr pipes open for far longer than the wait.
        let start = Instant::now();
        let out = run_bounded(
            &mut sh("sleep 90 & printf '%s' $!; exit 0"),
            HANG,
            Some(64),
            STDERR_LIMIT,
        )
        .unwrap();
        let took = start.elapsed();
        let pid = String::from_utf8(out.stdout.clone()).unwrap();
        let _ = Command::new("kill").arg(&pid).status();
        assert_eq!(out.code, Some(0));
        assert!(matches!(out.stdout_capture, Capture::Late { .. }));
        // Both streams were held. They share one wait.
        assert!(matches!(out.stderr_capture, Capture::Late { .. }));
        assert!(took < Duration::from_secs(60), "{took:?}");
        assert!(out.stdout_string().is_err());
    }
}
