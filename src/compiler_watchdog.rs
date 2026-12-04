//! Shared host compiler supervision. Not a process-tree or memory sandbox.
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use crate::{err, Result};

pub(crate) const COMPILER_DEADLINE:Duration=Duration::from_secs(60);
const DIAGNOSTIC_CAP:usize=64*1024;
const MAX_DIAGNOSTIC_READERS: usize = 16;
static READERS: AtomicUsize = AtomicUsize::new(0);

// A descendant can keep a diagnostic pipe open after the direct child
// exits. Retain the permit until its reader actually exits, so repeated
// timeouts cannot accumulate unlimited detached diagnostic readers.
struct ReaderPermit<'a>(&'a AtomicUsize);
impl<'a> ReaderPermit<'a> {
    fn acquire(counter: &'a AtomicUsize) -> Result<Self> {
        counter.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            if n < MAX_DIAGNOSTIC_READERS { Some(n + 1) } else { None }
        }).map_err(|_| "compiler diagnostic reader capacity exhausted")?;
        Ok(Self(counter))
    }
}
impl Drop for ReaderPermit<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The trusted compiler writes facts to a sidecar, never stdout. Bound the
/// diagnostic pipe while waiting for both child exit and EOF. Operational
/// failure is reported before callers admit facts.
/// Direct-child supervision only: not a descendant or OS memory sandbox.
pub(crate) fn supervise(cmd:&mut Command, timeout:Duration)->Result<(ExitStatus,Vec<u8>)>{
    use std::sync::mpsc;
    let permit=ReaderPermit::acquire(&READERS)?;
    let deadline=Instant::now().checked_add(timeout).ok_or("invalid compiler timeout")?;
    let mut child=cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(err)?;
    let result=(|| -> Result<(ExitStatus,Vec<u8>)>{
        let pipe=child.stderr.take().ok_or("missing compiler stderr")?;
        let (tx,rx)=mpsc::channel();
        std::thread::Builder::new().spawn(move||{
            let _permit=permit;
            let mut bytes=Vec::new();
            let result=pipe.take((DIAGNOSTIC_CAP+1) as u64).read_to_end(&mut bytes)
                .map_err(err).and_then(|_|{
                    if bytes.len()>DIAGNOSTIC_CAP{Err("compiler diagnostic budget exceeded".into())}
                    else{Ok(bytes)}
                });
            let _=tx.send(result);
        }).map_err(err)?;
        let mut status=None;
        let mut diagnostics=None;
        loop{
            if Instant::now()>=deadline{return Err("compiler deadline exceeded; no compiler facts admitted".into());}
            if status.is_none(){status=child.try_wait().map_err(err)?;}
            if let Some(exit)=status{
                if !matches!(exit.code(), Some(0 | 1)) {
                    return Err("compiler operational failure; no compiler facts admitted".into());
                }
                if let Some(bytes)=diagnostics.take(){return Ok((exit,bytes));}
            }
            if diagnostics.is_none(){
                match rx.recv_timeout(Duration::from_millis(10)){
                    Ok(r)=>diagnostics=Some(r?),
                    Err(mpsc::RecvTimeoutError::Timeout)=>{},
                    Err(mpsc::RecvTimeoutError::Disconnected)=>return Err("compiler diagnostic reader failed".into()),
                }
            }else{std::thread::sleep(Duration::from_millis(10));}
        }
    })();
    if result.is_err(){let _=child.kill();let _=child.wait();}
    result
}


#[cfg(test)]
mod reader_admission_tests {
    use super::*;
    #[test]
    fn bounded_permits_reject_without_mutating_and_release_on_drop() {
        let counter = AtomicUsize::new(0);
        let mut permits = Vec::new();
        for _ in 0..MAX_DIAGNOSTIC_READERS {
            permits.push(ReaderPermit::acquire(&counter).unwrap());
        }
        assert!(ReaderPermit::acquire(&counter).is_err());
        assert_eq!(counter.load(Ordering::Acquire), MAX_DIAGNOSTIC_READERS);
        permits.pop();
        permits.push(ReaderPermit::acquire(&counter).unwrap());
        drop(permits);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }
}
