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
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;",
        )
        .map_err(err)?;
        let s = Store { conn };
        s.migrate()?;
        Ok(s)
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
        let s = Store { conn };
        s.migrate()?;
        Ok(s)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(DDL).map_err(err)?;
        self.migrate_dependency_schema()?;
        let v: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        match v {
            None => {
                self.conn.execute("INSERT INTO meta(key,value) VALUES('schema_version',?1),('generation','0')",
                    params![SCHEMA_VERSION.to_string()]).map_err(err)?;
            }
            Some(v) if v == SCHEMA_VERSION.to_string() => {}
            Some(v) => return Err(format!("index schema v{v} is not supported by this build (v{SCHEMA_VERSION}); delete the index and re-run update")),
        }
        Ok(())
    }

    // Legacy dependency manifests do not bind exact facts. Discard only that
    // derived layer, not indexed facts or their generation, atomically.
    fn migrate_dependency_schema(&self) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(err)?;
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
        tx.commit().map_err(err)?;
        Ok(())
    }

    pub fn generation(&self) -> Result<i64> {
        let g: String = self
            .conn
            .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        g.parse().map_err(err)
    }

    pub(crate) fn bump_generation(tx: &rusqlite::Transaction<'_>) -> Result<i64> {
        tx.execute("UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key='generation'", [])
            .map_err(err)?;
        let g: String = tx
            .query_row("SELECT value FROM meta WHERE key='generation'", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        g.parse().map_err(err)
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
        s.migrate_dependency_schema().unwrap();
        assert_eq!(s.generation().unwrap(),7);
        assert_eq!(s.conn.query_row("SELECT id FROM units WHERE path='src/a.atto'",[],|r|r.get::<_,i64>(0)).unwrap(),42);
        for table in ["dep_snapshot_v1","dep_declaration_v1","dep_consumed_v1"] {
            assert_eq!(s.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap(),0);
        }
        s.conn.execute("INSERT INTO dep_snapshot_v1 VALUES(1,7,'new','facts')",[]).unwrap();
        s.migrate_dependency_schema().unwrap();
        assert_eq!(s.conn.query_row("SELECT facts_sha256 FROM dep_snapshot_v1",[],|r|r.get::<_,String>(0)).unwrap(),"facts");
    }
}
