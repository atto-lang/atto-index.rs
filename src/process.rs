//! Bounded subprocess execution for host-only Git/compiler calls.
//!
//! Compiler and Git output is drained concurrently so a child can never block
//! on a full pipe, but only a fixed prefix of stdout/stderr is retained. A wall
//! clock timeout kills the child and fails closed. stdin is always null so a
//! child cannot block waiting for terminal input.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::{err, Result};

/// How long to wait for stdout/stderr pipe EOF after the child exits. A
/// lingering descendant that inherited a pipe must not hang the caller.
const PIPE_EOF_GRACE: Duration = Duration::from_millis(500);

pub const COMPILER_TIMEOUT: Duration = Duration::from_secs(300);
pub const GIT_TIMEOUT: Duration = Duration::from_secs(120);
pub const STDERR_LIMIT: usize = 64 * 1024;
pub const DEFAULT_STDOUT_LIMIT: usize = 64 * 1024 * 1024;

pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

impl Output {
    pub fn stderr_lossy(&self) -> String {
        let mut s = String::from_utf8_lossy(&self.stderr).trim().to_string();
        if self.stderr_truncated {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str("[stderr truncated]");
        }
        s
    }

    pub fn stdout_string(&self) -> Result<String> {
        if self.stdout_truncated {
            return Err("command stdout was truncated or not fully captured".into());
        }
        String::from_utf8(self.stdout.clone()).map_err(err)
    }
}

type DrainResult = (Vec<u8>, bool);

fn drain(mut reader: impl Read + Send + 'static, limit: usize) -> mpsc::Receiver<DrainResult> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut truncated = false;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let room = limit.saturating_sub(kept.len());
                    if n > room {
                        truncated = true;
                        if room > 0 {
                            kept.extend_from_slice(&chunk[..room]);
                        }
                    } else {
                        kept.extend_from_slice(&chunk[..n]);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    truncated = true;
                    break;
                }
            }
        }
        let _ = tx.send((kept, truncated));
    });
    rx
}

fn collect(reader: Option<mpsc::Receiver<DrainResult>>) -> DrainResult {
    match reader {
        None => (Vec::new(), false),
        Some(rx) => match rx.recv_timeout(PIPE_EOF_GRACE) {
            Ok(v) => v,
            // Output is incomplete; fail closed rather than hanging.
            Err(_) => (Vec::new(), true),
        },
    }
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
                    let _ = collect(stdout_reader);
                    let _ = collect(stderr_reader);
                    return Err(format!("command timed out after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = collect(stdout_reader);
                let _ = collect(stderr_reader);
                return Err(err(e));
            }
        }
    };
    let (stdout, stdout_truncated) = collect(stdout_reader);
    let (stderr, stderr_truncated) = collect(stderr_reader);
    Ok(Output {
        code: status.code(),
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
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

    #[cfg(unix)]
    #[test]
    fn captures_bounded_prefix_and_drains_large_output() {
        let out = run_bounded(
            &mut sh("printf abcdef; printf 123456 >&2"),
            Duration::from_secs(5),
            Some(4),
            STDERR_LIMIT,
        )
        .unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout, b"abcd");
        assert!(out.stdout_truncated);
        assert!(out.stdout_string().is_err());
        assert_eq!(out.stderr, b"123456");
        assert!(!out.stderr_truncated);

        let out = run_bounded(
            &mut sh("i=0; while [ $i -lt 200000 ]; do printf x; i=$((i+1)); done"),
            Duration::from_secs(10),
            Some(128),
            16,
        )
        .unwrap();
        assert_eq!(out.stdout.len(), 128);
        assert!(out.stdout_truncated);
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
    fn lingering_descendant_pipe_does_not_hang_caller() {
        // The shell exits immediately, but the background sleep keeps the
        // inherited stdout/stderr pipes open.
        let start = Instant::now();
        let out = run_bounded(
            &mut sh("sleep 5 & printf done; exit 0"),
            Duration::from_secs(5),
            Some(64),
            STDERR_LIMIT,
        )
        .unwrap();
        assert_eq!(out.code, Some(0));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
        assert!(out.stdout_truncated);
        assert!(out.stdout_string().is_err());
    }
}
