//! Explicit maintenance for a writable AttoIndex store.
use crate::{err, store::Store, Result};
use rusqlite::DatabaseName;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checkpoint {
    /// SQLite could not acquire the checkpoint lock. Frame counts are unknown.
    Busy,
    /// Valid counts from this invocation. A reader may still pin older pages.
    Progress { log: u32, copied: u32 },
}

impl Checkpoint {
    /// Frames still to copy. This does not measure allocated file size.
    pub fn pending(self) -> Option<u32> {
        match self {
            Self::Busy => None,
            Self::Progress { log, copied } => log.checked_sub(copied),
        }
    }
}

impl Store {
    /// Attempt one PASSIVE checkpoint on main. Call outside the write transaction.
    /// A maintenance failure does not change the result of an earlier commit.
    pub fn checkpoint_passive(&self) -> Result<Checkpoint> {
        if !self.conn.is_autocommit() {
            return Err("checkpoint requires autocommit".into());
        }
        if self.conn.is_readonly(DatabaseName::Main).map_err(err)? {
            return Err("checkpoint requires a writable store".into());
        }
        let mode: String = self
            .conn
            .query_row("PRAGMA main.journal_mode", [], |r| r.get(0))
            .map_err(err)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err("checkpoint requires WAL mode".into());
        }
        let (busy, log, copied): (i64, i64, i64) = self
            .conn
            .query_row("PRAGMA main.wal_checkpoint(PASSIVE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(err)?;
        match busy {
            1 => Ok(Checkpoint::Busy),
            0 if (0..=log).contains(&copied) => Ok(Checkpoint::Progress {
                log: log.try_into().map_err(err)?,
                copied: copied.try_into().map_err(err)?,
            }),
            _ => Err("invalid checkpoint response".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_snapshot_defers_checkpoint_without_blocking_publication() {
        let dir = std::env::temp_dir().join(format!("atto-checkpoint-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("index.db");
        {
            let writer = Store::open(&path).unwrap();
            writer
                .conn
                .execute_batch("PRAGMA wal_autocheckpoint=0")
                .unwrap();
            let reader = Store::open_readonly(&path).unwrap();
            assert!(reader.checkpoint_passive().is_err());
            assert_eq!(writer.checkpoint_passive().unwrap().pending(), Some(0));
            reader
                .read_snapshot(|r| {
                    assert_eq!(r.generation()?, 0);
                    let tx = writer.conn.unchecked_transaction().map_err(err)?;
                    assert!(writer.checkpoint_passive().is_err());
                    Store::bump_generation(&tx)?;
                    tx.commit().map_err(err)?;
                    assert_eq!(writer.generation()?, 1);
                    assert!(writer.checkpoint_passive()?.pending().unwrap() > 0);
                    assert_eq!(r.generation()?, 0);
                    Ok(())
                })
                .unwrap();
            assert_eq!(writer.checkpoint_passive().unwrap().pending(), Some(0));
            assert_eq!(reader.generation().unwrap(), 1);
        }
        assert_eq!(Store::open(&path).unwrap().generation().unwrap(), 1);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(Store::open_memory().unwrap().checkpoint_passive().is_err());
        assert_eq!(Checkpoint::Busy.pending(), None);
    }
}
