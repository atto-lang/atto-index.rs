//! SQLite store. One file per workspace (`.atto/index/static.sqlite`).
//!
//! Incrementality contract:
//! * every fact row carries `unit_id`; `units` holds one row per source file;
//! * edges (`calls.callee`, `flows.dst/src`, guard parents ...) are qualified
//!   string keys (`<unit>::<local key>`), so replacing one unit never touches
//!   another unit's rows;
//! * a unit is replaced inside one transaction (`ON DELETE CASCADE`), and the
//!   store `generation` is bumped once per committed change set.

use rusqlite::{params, Connection, OptionalExtension};

use crate::{err, Result};

pub const SCHEMA_VERSION: i64 = 1;

/// (path, sha256, size, mtime_ns, compiler_version)
pub type UnitRow = (String, String, i64, i64, String);

const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS units (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  sha256 TEXT NOT NULL,
  size INTEGER NOT NULL DEFAULT 0,
  mtime_ns INTEGER NOT NULL DEFAULT 0,
  compiler TEXT NOT NULL,
  compiler_version TEXT NOT NULL,
  compiler_git_sha TEXT,
  schema TEXT NOT NULL,
  outcome TEXT NOT NULL,
  diagnostic TEXT,
  lines INTEGER NOT NULL,
  source TEXT,
  generation INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS unit_fact_receipts (
  unit_id INTEGER PRIMARY KEY REFERENCES units(id) ON DELETE CASCADE,
  fact_sha256 TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS functions (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  key TEXT NOT NULL PRIMARY KEY,
  qname TEXT NOT NULL, arity INTEGER NOT NULL, owner TEXT NOT NULL, ret TEXT NOT NULL,
  suspends INTEGER NOT NULL, line INTEGER NOT NULL, col INTEGER NOT NULL, end_line INTEGER NOT NULL,
  coverage TEXT NOT NULL, gaps TEXT NOT NULL, rejected TEXT
);
CREATE TABLE IF NOT EXISTS bindings (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  key TEXT NOT NULL PRIMARY KEY, fn TEXT NOT NULL, name TEXT NOT NULL, type TEXT NOT NULL,
  mutable INTEGER NOT NULL, role TEXT NOT NULL, param_index INTEGER,
  line INTEGER NOT NULL, col INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS refs (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  binding TEXT NOT NULL, fn TEXT NOT NULL, access TEXT NOT NULL,
  line INTEGER NOT NULL, col INTEGER NOT NULL, guard TEXT
);
CREATE TABLE IF NOT EXISTS field_refs (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  field TEXT NOT NULL, fn TEXT NOT NULL, access TEXT NOT NULL,
  line INTEGER NOT NULL, col INTEGER NOT NULL, guard TEXT
);
CREATE TABLE IF NOT EXISTS calls (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  fn TEXT NOT NULL, callee TEXT NOT NULL, call_kind TEXT NOT NULL, certainty TEXT NOT NULL,
  line INTEGER NOT NULL, col INTEGER NOT NULL, guard TEXT, args TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS flows (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  fn TEXT NOT NULL, dst TEXT NOT NULL, src TEXT NOT NULL, rel TEXT NOT NULL,
  line INTEGER NOT NULL, col INTEGER NOT NULL, guard TEXT
);
CREATE TABLE IF NOT EXISTS guards (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  key TEXT NOT NULL PRIMARY KEY, fn TEXT NOT NULL, parent TEXT, form TEXT NOT NULL,
  arm INTEGER NOT NULL, line INTEGER NOT NULL, col INTEGER NOT NULL, text TEXT NOT NULL,
  reads TEXT NOT NULL, negates TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sites (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  fn TEXT NOT NULL, line INTEGER NOT NULL, col INTEGER NOT NULL, guard TEXT
);
-- Explicit compiler-issued site identity; legacy positional sites remain
-- queryable but cannot be joined to runtime evidence by a guessed key.
CREATE TABLE IF NOT EXISTS site_keys (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  key TEXT NOT NULL PRIMARY KEY, fn TEXT NOT NULL,
  line INTEGER NOT NULL, col INTEGER NOT NULL, guard TEXT
);
CREATE INDEX IF NOT EXISTS ix_site_keys_unit ON site_keys(unit_id);
CREATE INDEX IF NOT EXISTS ix_functions_unit ON functions(unit_id);
CREATE INDEX IF NOT EXISTS ix_functions_qname ON functions(qname);
CREATE INDEX IF NOT EXISTS ix_bindings_unit ON bindings(unit_id);
CREATE INDEX IF NOT EXISTS ix_bindings_name ON bindings(name);
CREATE INDEX IF NOT EXISTS ix_bindings_fn ON bindings(fn);
CREATE INDEX IF NOT EXISTS ix_refs_unit ON refs(unit_id);
CREATE INDEX IF NOT EXISTS ix_refs_binding ON refs(binding);
CREATE INDEX IF NOT EXISTS ix_refs_line ON refs(unit_id, line);
CREATE INDEX IF NOT EXISTS ix_field_refs_unit ON field_refs(unit_id);
CREATE INDEX IF NOT EXISTS ix_field_refs_field ON field_refs(field);
CREATE INDEX IF NOT EXISTS ix_calls_unit ON calls(unit_id);
CREATE INDEX IF NOT EXISTS ix_calls_callee ON calls(callee);
CREATE INDEX IF NOT EXISTS ix_calls_fn ON calls(fn);
CREATE INDEX IF NOT EXISTS ix_flows_unit ON flows(unit_id);
CREATE INDEX IF NOT EXISTS ix_flows_dst ON flows(dst);
CREATE INDEX IF NOT EXISTS ix_flows_src ON flows(src);
CREATE INDEX IF NOT EXISTS ix_guards_unit ON guards(unit_id);
CREATE INDEX IF NOT EXISTS ix_guards_fn ON guards(fn);
CREATE INDEX IF NOT EXISTS ix_sites_unit ON sites(unit_id, line);
"#;

pub struct Store {
    pub conn: Connection,
}

impl Store {
    /// Budget for typed AQL queries, on the host only. An interrupted
    /// statement returns an error, never partial qualifying evidence.
    pub fn with_query_budget<T>(&self, query: impl FnOnce() -> Result<T>) -> Result<T> {
        crate::query_budget::run(&self.conn, 2000, std::time::Duration::from_secs(2), query)
    }

    pub fn read_snapshot<T>(&self, read: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        // Establish the main database snapshot before any graph traversal.
        let _generation = self.generation()?;
        let result = read(self)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }

    pub fn open(path: &std::path::Path) -> Result<Store> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(err)?;
            }
        }
        let conn = Connection::open(path).map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(err)?;
        conn.execute_batch(
            "PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;",
        )
        .map_err(err)?;
        let mut s = Store { conn };
        s.migrate()?;
        // journal_mode is persistent and cannot be changed in the schema
        // transaction. Admit the database first, then verify the actual mode.
        Self::enable_wal(&s.conn)?;
        Ok(s)
    }

    fn enable_wal(conn: &Connection) -> Result<()> {
        use std::time::{Duration, Instant};
        conn.busy_timeout(Duration::from_millis(250)).map_err(err)?;
        let started = Instant::now();
        let outcome = loop {
            let result = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0));
            match result {
                Ok(mode) if mode.eq_ignore_ascii_case("wal") => break Ok(()),
                Ok(mode) => break Err(format!("expected WAL journal mode, got {mode}")),
                Err(rusqlite::Error::SqliteFailure(ref failure, _))
                    if matches!(failure.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
                        && started.elapsed() < Duration::from_secs(5) =>
                {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => break Err(err(e)),
            }
        };
        conn.busy_timeout(Duration::from_secs(5)).map_err(err)?;
        outcome
    }

    /// Read-only handle for query servers (`PRAGMA query_only`).
    pub fn open_readonly(path: &std::path::Path) -> Result<Store> {
        if !path.exists() {
            return Err(format!(
                "{}: no index (run `atto-index update <root>` first)",
                path.display()
            ));
        }
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_millis(250)).map_err(err)?;
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")
            .map_err(err)?;
        // Admission is one read snapshot; never migrate or repair a read-only DB.
        {
            let tx = conn.unchecked_transaction().map_err(err)?;
            Self::validate_managed_schema(&tx)?;
            Self::validate_existing_metadata(&tx)?;
            tx.commit().map_err(err)?;
        }
        Ok(Store { conn })
    }

    /// Attach an operator-selected existing file. Bind both filename and alias;
    /// restrict alias names and percent-encode URI components to force mode=ro.
    pub fn attach_readonly(&self, alias: &str, path: &std::path::Path) -> Result<()> {
        if alias.is_empty()
            || alias.len() > 32
            || !alias
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic())
            || !alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || ["main", "temp"]
                .iter()
                .any(|n| alias.eq_ignore_ascii_case(n))
        {
            return Err("invalid attachment alias".into());
        }
        let path = path.canonicalize().map_err(err)?;
        if !path.is_file() {
            return Err("attachment must be an existing regular file".into());
        }
        let path = path.to_str().ok_or("attachment path must be UTF-8")?;
        let mut uri = String::from("file:");
        for b in path.bytes() {
            if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
                uri.push(b as char);
            } else {
                uri.push_str(&format!("%{b:02X}"));
            }
        }
        uri.push_str("?mode=ro");
        self.conn
            .execute("ATTACH DATABASE ?1 AS ?2", params![uri, alias])
            .map_err(err)?;
        Ok(())
    }

    pub fn open_memory() -> Result<Store> {
        let conn = Connection::open_in_memory().map_err(err)?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;").map_err(err)?;
        let mut s = Store { conn };
        s.migrate()?;
        Ok(s)
    }

    fn validate_existing_metadata(conn: &Connection) -> Result<()> {
        let version: Option<String> = conn.query_row(
            "SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)
        ).optional().map_err(err)?;
        match version.as_deref() {
            Some(v) if v == SCHEMA_VERSION.to_string() => {}
            Some(v) => return Err(format!("index schema v{v} is not supported by this build (v{SCHEMA_VERSION}); rebuild the index explicitly")),
            None => return Err("unversioned index metadata; rebuild the index explicitly".into()),
        }
        let generation: String = conn.query_row(
            "SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)
        ).map_err(err)?;
        Self::parse_generation(&generation)?;
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        // Serialize schema admission, initialization and additive migration.
        // Do not modify an unsupported or ambiguous database before admission.
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        let has_meta: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='meta')",
            [], |r| r.get(0)
        ).map_err(err)?;
        if has_meta {
            Self::validate_existing_metadata(&tx)?;
        } else {
            let nonempty: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
                [], |r| r.get(0)
            ).map_err(err)?;
            if nonempty {
                return Err("nonempty unversioned database; rebuild the index explicitly".into());
            }
        }
        tx.execute_batch(DDL).map_err(err)?;
        tx.execute_batch(include_str!("../schema/dependency_manifest_v1.sql")).map_err(err)?;
        Self::validate_managed_schema(&tx)?;
        if !has_meta {
            tx.execute("INSERT INTO meta(key,value) VALUES('schema_version',?1),('generation','0')",
                params![SCHEMA_VERSION.to_string()]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(())
    }

    // Deliberately conservative schema admission: compare the managed
    // catalog to the schema produced by this build of SQLite. This is not
    // semantic SQL equivalence, data integrity checking, or authentication.
    fn validate_managed_schema(conn: &Connection) -> Result<()> {
        use std::collections::BTreeSet;
        type CatalogRow = (String, String, String, Option<String>);
        fn catalog(conn: &Connection) -> Result<BTreeSet<CatalogRow>> {
            let mut stmt = conn.prepare(
                "SELECT type,name,tbl_name,sql FROM main.sqlite_schema"
            ).map_err(err)?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(err)?;
            rows.collect::<rusqlite::Result<BTreeSet<_>>>().map_err(err)
        }

        let reference = Connection::open_in_memory().map_err(err)?;
        reference.execute_batch(DDL).map_err(err)?;
        reference.execute_batch(include_str!("../schema/dependency_manifest_v1.sql")).map_err(err)?;
        let expected = catalog(&reference)?;
        let managed: BTreeSet<String> = expected.iter()
            .filter(|row| row.0 == "table")
            .map(|row| row.2.to_ascii_lowercase()).collect();
        let actual: BTreeSet<_> = catalog(conn)?.into_iter()
            .filter(|row| managed.contains(&row.2.to_ascii_lowercase())).collect();
        if actual != expected {
            return Err("incompatible managed index schema; rebuild the index explicitly".into());
        }
        Ok(())
    }

    pub fn generation(&self) -> Result<i64> {
        let g: String = self
            .conn
            .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        Self::parse_generation(&g)
    }

    pub(crate) fn parse_generation(raw: &str) -> Result<i64> {
        let value: i64 = raw.parse().map_err(err)?;
        if value < 0 || value.to_string() != raw {
            return Err("invalid canonical index generation".into());
        }
        Ok(value)
    }

    pub(crate) fn bump_generation(tx: &rusqlite::Transaction<'_>) -> Result<i64> {
        let raw: String = tx
            .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        let next = Self::parse_generation(&raw)?
            .checked_add(1)
            .ok_or("index generation exhausted")?;
        let changed = tx.execute(
            "UPDATE meta SET value=?1 WHERE key='generation' AND value=?2",
            params![next.to_string(), raw],
        ).map_err(err)?;
        if changed != 1 {
            return Err("index generation changed; retry".into());
        }
        Ok(next)
    }

    /// (path, sha256, size, mtime_ns, compiler_version) for every unit.
    pub fn unit_inventory(&self) -> Result<Vec<UnitRow>> {
        let mut st = self
            .conn
            .prepare("SELECT path, sha256, size, mtime_ns, compiler_version FROM units")
            .map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)
    }

    pub fn remove_units(&mut self, paths: &[String]) -> Result<usize> {
        if paths.is_empty() {
            self.generation()?;
            return Ok(0);
        }
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        let raw: String = tx.query_row(
            "SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)
        ).map_err(err)?;
        Self::parse_generation(&raw)?;
        let mut n = 0;
        for p in paths {
            n += tx
                .execute("DELETE FROM units WHERE path=?1", params![p])
                .map_err(err)?;
        }
        if n != 0 {
            // Manual inventory mutation invalidates compiler refresh provenance.
            tx.execute("DELETE FROM meta WHERE key='refresh_identity_v1'", []).map_err(err)?;
            Store::bump_generation(&tx)?;
        }
        tx.commit().map_err(err)?;
        Ok(n)
    }

    /// Refresh stat metadata for a unit whose content hash is unchanged.
    pub fn touch_unit(&self, path: &str, size: i64, mtime_ns: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE units SET size=?2, mtime_ns=?3 WHERE path=?1",
                params![path, size, mtime_ns],
            )
            .map_err(err)?;
        Ok(())
    }
}


#[cfg(test)]
mod canonical_generation_regressions {
    use super::*;

    fn raw(store: &Store) -> String {
        store.conn.query_row(
            "SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)
        ).unwrap()
    }

    #[test]
    fn malformed_generation_is_never_normalized_or_advanced() {
        let mut store = Store::open_memory().unwrap();
        for bad in ["bogus", "-1", "-0", "+1", "01", "1e3", " 1", "1 ", "",
                    "9223372036854775808", "18446744073709551615"] {
            store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [bad]).unwrap();
            assert!(store.generation().is_err(), "read accepted {bad:?}");
            let tx = store.conn.transaction().unwrap();
            assert!(Store::bump_generation(&tx).is_err(), "write accepted {bad:?}");
            // Even if the caller commits after the error, the generation was untouched.
            tx.commit().unwrap();
            assert_eq!(raw(&store), bad);
        }
    }

    #[test]
    fn maximum_generation_is_reachable_but_cannot_wrap_or_change() {
        let mut store = Store::open_memory().unwrap();
        store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'",
            [(i64::MAX - 1).to_string()]).unwrap();
        let tx = store.conn.transaction().unwrap();
        assert_eq!(Store::bump_generation(&tx).unwrap(), i64::MAX);
        tx.commit().unwrap();
        assert_eq!(store.generation().unwrap(), i64::MAX);
        let tx = store.conn.transaction().unwrap();
        assert!(Store::bump_generation(&tx).is_err());
        tx.commit().unwrap();
        assert_eq!(raw(&store), i64::MAX.to_string());
    }

    #[test]
    fn generation_update_rolls_back_and_missing_metadata_fails_closed() {
        let mut store = Store::open_memory().unwrap();
        let tx = store.conn.transaction().unwrap();
        assert_eq!(Store::bump_generation(&tx).unwrap(), 1);
        tx.rollback().unwrap();
        assert_eq!(store.generation().unwrap(), 0);
        store.conn.execute("DELETE FROM meta WHERE key='generation'", []).unwrap();
        assert!(store.generation().is_err());
        let tx = store.conn.transaction().unwrap();
        assert!(Store::bump_generation(&tx).is_err());
        tx.commit().unwrap();
        assert!(store.generation().is_err());
    }
}


#[cfg(test)]
mod removal_generation_regressions {
    use super::*;

    fn seeded() -> (Store, String) {
        let mut store = Store::open_memory().unwrap();
        let unit = crate::facts::parse(include_str!("../tests/fixtures/pay.jsonl")).unwrap();
        crate::ingest::replace_unit(&mut store, &unit, None, 0, 0).unwrap();
        store.conn.execute("INSERT INTO meta(key,value) VALUES('refresh_identity_v1','compiler')", []).unwrap();
        (store, unit.path)
    }

    fn identity(store: &Store) -> Option<String> {
        store.conn.query_row("SELECT value FROM meta WHERE key='refresh_identity_v1'", [], |r| r.get(0)).optional().unwrap()
    }

    #[test]
    fn missing_paths_do_not_advance_or_invalidate() {
        let (mut store, _) = seeded();
        for generation in [1, i64::MAX] {
            store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [generation.to_string()]).unwrap();
            assert_eq!(store.remove_units(&[]).unwrap(), 0);
            assert_eq!(store.remove_units(&["missing.atto".into()]).unwrap(), 0);
            assert_eq!(store.generation().unwrap(), generation);
            assert_eq!(identity(&store).as_deref(), Some("compiler"));
        }
    }

    #[test]
    fn actual_removal_advances_once_and_invalidates_refresh_identity() {
        let (mut store, path) = seeded();
        let old = store.generation().unwrap();
        assert_eq!(store.remove_units(&[path.clone(), path, "missing.atto".into()]).unwrap(), 1);
        assert_eq!(store.generation().unwrap(), old + 1);
        assert!(store.unit_inventory().unwrap().is_empty());
        assert_eq!(identity(&store), None);
    }

    #[test]
    fn exhausted_or_malformed_generation_preserves_inventory_and_identity() {
        let (mut store, path) = seeded();
        let before = store.unit_inventory().unwrap();
        for raw in [i64::MAX.to_string(), "01".into(), "bogus".into()] {
            store.conn.execute("UPDATE meta SET value=?1 WHERE key='generation'", [&raw]).unwrap();
            assert!(store.remove_units(std::slice::from_ref(&path)).is_err());
            assert_eq!(store.unit_inventory().unwrap(), before);
            assert_eq!(identity(&store).as_deref(), Some("compiler"));
            let after: String = store.conn.query_row("SELECT value FROM meta WHERE key='generation'", [], |r| r.get(0)).unwrap();
            assert_eq!(after, raw);
        }
        assert!(store.remove_units(&[]).is_err());
        assert!(store.remove_units(&["missing.atto".into()]).is_err());
    }
}


#[cfg(test)]
mod atomic_migration_regressions {
    use super::*;

    fn schema(store: &Store) -> Vec<String> {
        let mut stmt = store.conn.prepare("SELECT name FROM sqlite_schema ORDER BY name").unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
    }

    fn raw_store() -> Store {
        Store { conn: Connection::open_in_memory().unwrap() }
    }

    #[test]
    fn unsupported_and_incomplete_metadata_do_not_create_schema_objects() {
        for (version, generation) in [(Some("2"), Some("0")), (None, Some("0")),
            (Some("1"), None), (Some("1"), Some("01")), (Some("1"), Some("-1"))] {
            let mut store = raw_store();
            store.conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);").unwrap();
            if let Some(v) = version {
                store.conn.execute("INSERT INTO meta VALUES('schema_version',?1)", [v]).unwrap();
            }
            if let Some(g) = generation {
                store.conn.execute("INSERT INTO meta VALUES('generation',?1)", [g]).unwrap();
            }
            let before = schema(&store);
            assert!(store.migrate().is_err());
            assert_eq!(schema(&store), before);
        }
    }

    #[test]
    fn initialization_is_idempotent_and_rejects_unversioned_nonempty_database() {
        let mut store = raw_store();
        store.migrate().unwrap();
        let before = schema(&store);
        assert_eq!(store.generation().unwrap(), 0);
        store.migrate().unwrap();
        assert_eq!(schema(&store), before);
        assert_eq!(store.generation().unwrap(), 0);
        let mut foreign = raw_store();
        foreign.conn.execute_batch("CREATE TABLE unrelated(x);").unwrap();
        let before = schema(&foreign);
        assert!(foreign.migrate().is_err());
        assert_eq!(schema(&foreign), before);
    }

    #[test]
    fn ddl_failure_rolls_back_all_additive_schema_changes() {
        let mut store = raw_store();
        // A supported older schema with a conflicting index name. Earlier DDL
        // can succeed, but the entire migration must roll back on the conflict.
        store.conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            INSERT INTO meta VALUES('schema_version','1'),('generation','0');
            CREATE TABLE ix_functions_unit(x);").unwrap();
        let before = schema(&store);
        assert!(store.migrate().is_err());
        assert_eq!(schema(&store), before);
        assert_eq!(store.generation().unwrap(), 0);
    }
}


#[cfg(test)]
mod wal_startup_regressions {
    use super::*;

    fn directory() -> std::path::PathBuf {
        static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("atto-wal-startup-{}-{}", std::process::id(),
            ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn unsupported_database_is_not_switched_to_wal() {
        let dir = directory();
        let path = dir.join("index.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            INSERT INTO meta VALUES('schema_version','2'),('generation','0');").unwrap();
        drop(conn);
        assert!(Store::open(&path).is_err());
        let conn = Connection::open(&path).unwrap();
        let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete");
        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn non_wal_result_is_not_accepted() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(Store::enable_wal(&conn).is_err());
        let timeout: i64 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).unwrap();
        assert_eq!(timeout, 5000);
    }

    #[test]
    fn concurrent_opens_initialize_once_and_all_use_wal() {
        let dir = directory();
        let path = dir.join("index.sqlite");
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                let path = &path;
                let barrier = &barrier;
                handles.push(scope.spawn(move || {
                    barrier.wait();
                    let store = Store::open(path).unwrap();
                    assert_eq!(store.generation().unwrap(), 0);
                    let mode: String = store.conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
                    assert_eq!(mode, "wal");
                }));
            }
            for handle in handles { handle.join().unwrap(); }
        });
        let store = Store::open(&path).unwrap();
        let integrity: String = store.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(integrity, "ok");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}


#[cfg(test)]
mod managed_schema_catalog_regressions {
    use super::*;

    #[test]
    fn canonical_schema_allows_unrelated_extension_tables() {
        let mut store = Store::open_memory().unwrap();
        store.conn.execute_batch("CREATE TABLE extension_data(x TEXT);").unwrap();
        store.migrate().unwrap();
        assert_eq!(store.generation().unwrap(), 0);
    }

    #[test]
    fn incompatible_managed_definition_rolls_back_additive_ddl() {
        let mut store = Store { conn: Connection::open_in_memory().unwrap() };
        // Use the canonical metadata definition, but omit required UNIQUE
        // from units.path. The later DDL is otherwise valid.
        store.conn.execute_batch(DDL.split("CREATE TABLE IF NOT EXISTS unit_fact_receipts").next().unwrap()
            .replace("path TEXT NOT NULL UNIQUE", "path TEXT NOT NULL").as_str()).unwrap();
        store.conn.execute_batch("INSERT INTO meta VALUES('schema_version','1'),('generation','0');").unwrap();
        let before: i64 = store.conn.query_row("SELECT COUNT(*) FROM main.sqlite_schema", [], |r| r.get(0)).unwrap();
        assert!(store.migrate().is_err());
        let after: i64 = store.conn.query_row("SELECT COUNT(*) FROM main.sqlite_schema", [], |r| r.get(0)).unwrap();
        assert_eq!(before, after);
        assert_eq!(store.generation().unwrap(), 0);
    }

    #[test]
    fn unexpected_managed_trigger_or_index_rejected() {
        for sql in [
            "CREATE TRIGGER extra AFTER INSERT ON units BEGIN DELETE FROM units; END;",
            "CREATE UNIQUE INDEX extra ON units(sha256);",
            "CREATE INDEX extra ON units(sha256);",
        ] {
            let mut store = Store::open_memory().unwrap();
            store.conn.execute_batch(sql).unwrap();
            assert!(store.migrate().is_err());
            let exists: bool = store.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE name='extra')", [], |r| r.get(0)
            ).unwrap();
            assert!(exists);
        }
    }
}


#[cfg(test)]
mod readonly_admission_regressions {
    use super::*;

    fn directory() -> std::path::PathBuf {
        static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("atto-readonly-admission-{}-{}", std::process::id(),
            ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn valid_readonly_open_does_not_admit_writes() {
        let dir = directory();
        let path = dir.join("index.sqlite");
        drop(Store::open(&path).unwrap());
        let store = Store::open_readonly(&path).unwrap();
        assert_eq!(store.generation().unwrap(), 0);
        assert!(store.conn.execute("UPDATE meta SET value='1' WHERE key='generation'", []).is_err());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn readonly_rejects_invalid_metadata_and_incomplete_catalog_without_repair() {
        let dir = directory();
        for (i, sql) in [
            "UPDATE meta SET value='2' WHERE key='schema_version'",
            "DELETE FROM meta WHERE key='generation'",
            "UPDATE meta SET value='01' WHERE key='generation'",
            "DROP INDEX ix_functions_unit",
            "CREATE TRIGGER extra AFTER INSERT ON units BEGIN DELETE FROM units; END",
        ].iter().enumerate() {
            let path = dir.join(format!("{i}.sqlite"));
            drop(Store::open(&path).unwrap());
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(sql).unwrap();
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
            drop(conn);
            let before = std::fs::read(&path).unwrap();
            assert!(Store::open_readonly(&path).is_err(), "{sql}");
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
