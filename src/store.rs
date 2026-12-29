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

/// Create missing directories owner-only on Unix (existing directories are
/// left unchanged). Used for index, cache and runtime sidecar paths.
pub(crate) fn create_private_dir_all(path: &std::path::Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(err)
}

#[cfg(unix)]
pub(crate) fn restrict_owner_only(path: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(err(e)),
    }
}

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
CREATE TABLE IF NOT EXISTS unit_local_fact_bundles (
  unit_id INTEGER PRIMARY KEY REFERENCES units(id) ON DELETE CASCADE,
  payload_sha256 TEXT NOT NULL CHECK(length(payload_sha256)=64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
  payload BLOB NOT NULL CHECK(typeof(payload)='blob' AND length(payload) BETWEEN 1 AND 67108864)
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
-- Derived similarity index only; rebuilt from facts on ingest, cascades
-- with its unit. Never authoritative for semantic queries.
CREATE TABLE IF NOT EXISTS vectors (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  key TEXT NOT NULL PRIMARY KEY,
  dim INTEGER NOT NULL CHECK(dim BETWEEN 8 AND 1024),
  embedding BLOB NOT NULL CHECK(typeof(embedding)='blob' AND length(embedding)=dim*4),
  source_sha256 TEXT NOT NULL,
  generation INTEGER NOT NULL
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
                create_private_dir_all(dir)?;
            }
        }
        let conn = Connection::open(path).map_err(err)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;",
        )
        .map_err(err)?;
        let s = Store { conn };
        s.migrate()?;
        #[cfg(unix)]
        {
            // The index stores source snippets and compiler facts. Keep the
            // database and WAL sidecars owner-only.
            restrict_owner_only(path)?;
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = path.as_os_str().to_os_string();
                sidecar.push(suffix);
                restrict_owner_only(std::path::Path::new(&sidecar))?;
            }
        }
        Ok(s)
    }

    /// Read-only handle for query servers (`PRAGMA query_only`).
    pub fn open_readonly(path: &std::path::Path) -> Result<Store> {
        if !path.is_file() {
            return Err(format!(
                "{}: no index (run `atto-index update <root>` first)",
                path.display()
            ));
        }
        // No SQLITE_OPEN_URI: the path is a literal filesystem path, never a
        // URI that could redirect or reinterpret the target.
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_millis(250))
            .map_err(err)?;
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")
            .map_err(err)?;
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
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")
            .map_err(err)?;
        let s = Store { conn };
        s.migrate()?;
        Ok(s)
    }

    fn migrate(&self) -> Result<()> {

        // Admit the existing database before changing any schema. Keep legacy
        // dependency invalidation and the complete migration in one transaction.
        let tx = rusqlite::Transaction::new_unchecked(&self.conn,
            rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        let has_meta: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
            [], |r| r.get(0)).map_err(err)?;
        if has_meta {
            let v: String = tx.query_row("SELECT value FROM meta WHERE key='schema_version'",
                [], |r| r.get(0)).map_err(err)?;
            if v != SCHEMA_VERSION.to_string() {
                return Err(format!("unsupported index schema v{v}; rebuild index"));
            }
            let raw: String = tx.query_row("SELECT value FROM meta WHERE key='generation'",
                [], |r| r.get(0)).map_err(err)?;
            Self::parse_generation(&raw)?;
        } else {
            let nonempty: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name NOT GLOB 'sqlite_*')",
                [], |r| r.get(0)).map_err(err)?;
            if nonempty {
                return Err("unversioned nonempty database; rebuild index".into());

            }
        }
        tx.execute_batch(DDL).map_err(err)?;
        tx.execute_batch(crate::diagnostics::DDL).map_err(err)?;
        tx.execute_batch(crate::package_scopes::DDL).map_err(err)?;
        Self::migrate_dependency_schema_in_tx(&tx)?;
        tx.execute_batch(include_str!("../schema/error_inventory_v1.sql")).map_err(err)?;
        if !has_meta {
            tx.execute("INSERT INTO meta(key,value) VALUES('schema_version',?1),('generation','0')",
                params![SCHEMA_VERSION.to_string()]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(())
    }

    // Legacy dependency manifests do not bind exact facts. Discard only that
    // derived layer, not indexed facts or their generation, atomically.
    fn migrate_dependency_schema_in_tx(tx: &rusqlite::Transaction<'_>) -> Result<()> {
        let columns = {
            let mut stmt = tx.prepare("PRAGMA table_info(dep_snapshot_v1)").map_err(err)?;
            let rows = stmt.query_map([], |r| r.get::<_,String>(1)).map_err(err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
        };
        let names: Vec<_> = columns.iter().map(String::as_str).collect();
        match names.as_slice() {
            ["singleton","fact_generation","config_sha256"] =>
                tx.execute_batch(include_str!("../schema/dependency_manifest_rebind_v1.sql")).map_err(err)?,
            [] | ["singleton","fact_generation","config_sha256","facts_sha256"] => {},
            _ => return Err("unsupported dependency snapshot layout; rebuild index".into()),
        }
        tx.execute_batch(include_str!("../schema/dependency_manifest_v1.sql")).map_err(err)?;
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
        let changed = tx
            .execute(
                "UPDATE meta SET value=?1 WHERE key='generation' AND value=?2",
                params![next.to_string(), raw],
            )
            .map_err(err)?;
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
            return Ok(0);
        }
        let tx = self.conn.transaction().map_err(err)?;
        let mut n = 0;
        for p in paths {
            n += tx
                .execute("DELETE FROM units WHERE path=?1", params![p])
                .map_err(err)?;
        }
        Store::bump_generation(&tx)?;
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
        store
            .conn
            .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
                r.get(0)
            })
            .unwrap()
    }

    #[test]
    fn malformed_generation_is_never_normalized_or_advanced() {
        let mut store = Store::open_memory().unwrap();
        for bad in [
            "bogus",
            "-1",
            "-0",
            "+1",
            "01",
            "1e3",
            " 1",
            "1 ",
            "",
            "9223372036854775808",
            "18446744073709551615",
        ] {
            store
                .conn
                .execute("UPDATE meta SET value=?1 WHERE key='generation'", [bad])
                .unwrap();
            assert!(store.generation().is_err(), "read accepted {bad:?}");
            let tx = store.conn.transaction().unwrap();
            assert!(
                Store::bump_generation(&tx).is_err(),
                "write accepted {bad:?}"
            );
            // Even if the caller commits after the error, the generation was untouched.
            tx.commit().unwrap();
            assert_eq!(raw(&store), bad);
        }
    }

    #[test]
    fn maximum_generation_is_reachable_but_cannot_wrap_or_change() {
        let mut store = Store::open_memory().unwrap();
        store
            .conn
            .execute(
                "UPDATE meta SET value=?1 WHERE key='generation'",
                [(i64::MAX - 1).to_string()],
            )
            .unwrap();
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
        store
            .conn
            .execute("DELETE FROM meta WHERE key='generation'", [])
            .unwrap();
        assert!(store.generation().is_err());
        let tx = store.conn.transaction().unwrap();
        assert!(Store::bump_generation(&tx).is_err());
        tx.commit().unwrap();
        assert!(store.generation().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn readonly_open_treats_file_uri_like_names_literally() {
        let root = std::env::temp_dir().join(format!(
            "atto-store-literal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("file:probe?mode=rw");
        let store = Store::open(&path).unwrap();
        drop(store);
        let reader = Store::open_readonly(&path).unwrap();
        assert_eq!(reader.generation().unwrap(), 0);
        drop(reader);
        assert!(Store::open_readonly(std::path::Path::new("file:/no/such/index.sqlite")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn newly_created_index_and_database_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "atto-store-private-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join(".atto").join("index").join("static.sqlite");
        let store = Store::open(&path).unwrap();
        drop(store);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = path.as_os_str().to_os_string();
            sidecar.push(suffix);
            let p = std::path::PathBuf::from(sidecar);
            if p.exists() {
                assert_eq!(
                    std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod dependency_migration_tests {
    use super::*;
    #[test]
    fn legacy_manifest_is_invalidated_without_rewriting_facts() {
        let s = Store::open_memory().unwrap();
        s.conn.execute_batch("DROP TABLE dep_snapshot_v1;
            CREATE TABLE dep_snapshot_v1(singleton INTEGER PRIMARY KEY, fact_generation INTEGER NOT NULL, config_sha256 TEXT NOT NULL);
            INSERT INTO dep_snapshot_v1 VALUES(1,7,'legacy');
            INSERT INTO dep_declaration_v1 VALUES('a','i','b','a'),('b','i','b','a');
            INSERT INTO dep_consumed_v1 VALUES('a','b','interface','i'),('b','a','interface','i');
            UPDATE meta SET value='7' WHERE key='generation';
            INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
                VALUES(42,'src/a.atto','source','compiler','1','v1','accepted',1,7);").unwrap();
        s.migrate().unwrap();
        assert_eq!(s.generation().unwrap(),7);
        assert_eq!(s.conn.query_row("SELECT id FROM units WHERE path='src/a.atto'",[],|r|r.get::<_,i64>(0)).unwrap(),42);
        for table in ["dep_snapshot_v1","dep_declaration_v1","dep_consumed_v1"] {
            assert_eq!(s.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap(),0);
        }
        s.conn.execute("INSERT INTO dep_snapshot_v1 VALUES(1,7,'new','facts')",[]).unwrap();
        s.migrate().unwrap();
        assert_eq!(s.conn.query_row("SELECT facts_sha256 FROM dep_snapshot_v1",[],|r|r.get::<_,String>(0)).unwrap(),"facts");
    }

    #[test]
    fn foreign_sqlite_prefix_table_is_not_an_empty_database() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE sqliteX_foreign(payload TEXT);
            INSERT INTO sqliteX_foreign VALUES('preserve');").unwrap();
        let s = Store { conn };
        assert!(s.migrate().is_err());
        assert_eq!(s.conn.query_row("SELECT payload FROM sqliteX_foreign", [],
            |r| r.get::<_, String>(0)).unwrap(), "preserve");
        assert_eq!(s.conn.query_row("SELECT count(*) FROM sqlite_master WHERE name='meta'",
            [], |r| r.get::<_,i64>(0)).unwrap(), 0);
    }

    #[test]
    fn unsupported_version_never_invalidates_legacy_manifest() {
        let s = Store::open_memory().unwrap();
        s.conn.execute_batch("DROP TABLE dep_snapshot_v1;
            CREATE TABLE dep_snapshot_v1(singleton INTEGER PRIMARY KEY, fact_generation INTEGER NOT NULL, config_sha256 TEXT NOT NULL);
            INSERT INTO dep_snapshot_v1 VALUES(1,7,'legacy');
            UPDATE meta SET value='unsupported' WHERE key='schema_version';").unwrap();
        assert!(s.migrate().is_err());
        assert_eq!(s.conn.query_row("SELECT config_sha256 FROM dep_snapshot_v1",[],|r|r.get::<_,String>(0)).unwrap(),"legacy");
        assert_eq!(s.conn.query_row("SELECT count(*) FROM pragma_table_info('dep_snapshot_v1')",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    }
}
