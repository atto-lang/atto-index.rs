//! Shared host compiler supervision. Not a process-tree or memory sandbox.
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use std::io::Read;
use crate::{err, Result};

pub(crate) const COMPILER_DEADLINE:Duration=Duration::from_secs(60);
const DIAGNOSTIC_CAP:usize=64*1024;

/// The trusted compiler writes facts to a sidecar, never stdout. Bound the
/// diagnostic pipe while waiting for both child exit and EOF. Operational
/// failure is reported before callers admit facts.
/// Direct-child supervision only: not a descendant or OS memory sandbox.
pub(crate) fn supervise(cmd:&mut Command, timeout:Duration)->Result<(ExitStatus,Vec<u8>)>{
    supervise_declining(cmd,timeout,None)
}

/// As `supervise`, but also returns exit 2 when stderr starts with `declined`:
/// the compiler ran and said why it publishes no facts for this one file.
pub(crate) fn supervise_declining(cmd:&mut Command, timeout:Duration, declined:Option<&str>)->Result<(ExitStatus,Vec<u8>)>{
    use std::sync::mpsc;
    let deadline=Instant::now()+timeout;
    let mut child=cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(err)?;
    let result=(|| -> Result<(ExitStatus,Vec<u8>)>{
        let pipe=child.stderr.take().ok_or("missing compiler stderr")?;
        let (tx,rx)=mpsc::channel();
        std::thread::Builder::new().spawn(move||{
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
                let may_decline=declined.is_some()&&exit.code()==Some(2);
                if !matches!(exit.code(), Some(0 | 1))
                    && !(may_decline && diagnostics.as_ref().is_none_or(|d:&Vec<u8>|d.starts_with(declined.unwrap_or_default().as_bytes()))) {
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

