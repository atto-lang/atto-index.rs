//! Optional, local session leases. No writes to the compiler's index.
use rusqlite::{params, Connection, OpenFlags};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

pub(crate) struct Lease {
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn path() -> Option<PathBuf> {
    std::env::var_os("ATTO_INDEX_SESSIONS_DB").map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.extension().is_some_and(|s| s == "sqlite"))
}

fn register(db: &Connection, name: &str, version: &str, refresh: bool, pr: bool) -> rusqlite::Result<String> {
    db.busy_timeout(Duration::from_millis(250))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;
        CREATE TABLE IF NOT EXISTS index_sessions_v1(
          id TEXT PRIMARY KEY, pid INTEGER, client TEXT, version TEXT,
          refresh INTEGER, pr INTEGER, seen INTEGER);
        DELETE FROM index_sessions_v1 WHERE seen < unixepoch()-30;")?;
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
    db.query_row("INSERT INTO index_sessions_v1 VALUES(lower(hex(randomblob(16))),?1,?2,?3,?4,?5,unixepoch()) RETURNING id",
        params![std::process::id(),clean(name),clean(version),refresh,pr], |r| r.get(0))
}

pub(crate) fn start(client: &Value, refresh: bool, pr: bool) -> Option<Lease> {
    let db = Connection::open(path()?).ok()?;
    let id = register(&db, client["name"].as_str()?, client["version"].as_str()?, refresh, pr).ok()?;
    let (stop, rx) = mpsc::channel();
    let worker = thread::Builder::new().name("index-session".into()).spawn(move || {
        while matches!(rx.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Timeout)) {
            let _ = db.execute("UPDATE index_sessions_v1 SET seen=unixepoch() WHERE id=?1", [&id]);
        }
        let _ = db.execute("DELETE FROM index_sessions_v1 WHERE id=?1", [&id]);
    }).ok()?;
    Some(Lease { stop, worker: Some(worker) })
}

fn rows(db: &Connection) -> rusqlite::Result<Value> {
    let mut stmt = db.prepare("SELECT pid,client,version,refresh,pr,unixepoch()-seen FROM index_sessions_v1
        WHERE seen BETWEEN unixepoch()-30 AND unixepoch() ORDER BY seen DESC LIMIT 64")?;
    let clients = stmt.query_map([], |r| Ok(json!({
        "pid":r.get::<_,i64>(0)?, "client":r.get::<_,String>(1)?, "version":r.get::<_,String>(2)?,
        "auto_refresh":r.get::<_,bool>(3)?, "pr_analysis":r.get::<_,bool>(4)?, "age_seconds":r.get::<_,i64>(5)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"server":"atto-index","version":env!("CARGO_PKG_VERSION"),"transport":"stdio","sessions":clients}))
}

/// For the authenticated local console only. Names are reported by clients.
pub fn snapshot() -> Result<Value,String> {
    let file = path().ok_or("Set ATTO_INDEX_SESSIONS_DB to a private absolute .sqlite path")?;
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_|"Session registry unavailable. Start an opted-in MCP client.")?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;").map_err(|_|"Registry unavailable")?;
    rows(&db).map_err(|_|"Cannot read session registry".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_visibility_and_expiry() {
        let db = Connection::open_in_memory().unwrap();
        let id = register(&db,"agent\nA","1",true,false).unwrap();
        register(&db,"agent B","2",false,true).unwrap();
        assert_eq!(rows(&db).unwrap()["sessions"].as_array().unwrap().len(),2);
        db.execute("UPDATE index_sessions_v1 SET seen=unixepoch()-31 WHERE id=?1",[id]).unwrap();
        let v = rows(&db).unwrap();
        assert_eq!(v["sessions"].as_array().unwrap().len(),1);
        assert_eq!(v["sessions"][0]["client"],"agent B");
        assert_eq!(v["sessions"][0]["pr_analysis"],true);
    }
}
