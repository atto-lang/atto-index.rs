//! Optional manifest-entry scope labels. They confer no import authority.
use crate::{
    compiler_watchdog::{supervise, COMPILER_DEADLINE},
    diagnostic_scope::Scope,
    err,
    update::{hex_sha256, read_bounded, read_text_bounded, FileStat},
    Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) type Map = BTreeMap<String, Scope>;
pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS package_scope_cache_v1 (
    directory TEXT PRIMARY KEY,
    input_sha TEXT NOT NULL,
    response TEXT NOT NULL CHECK(length(CAST(response AS BLOB))<=32768),
    receipt TEXT NOT NULL
) WITHOUT ROWID;";

#[derive(Default)]
pub(crate) struct Cache {
    entries: BTreeMap<String, (String, String, String)>,
    pub(crate) hits: usize,
}

// The cache saves resolver launches only. Decode and check containment
// against today's inventory even on hits.
fn receipt(key: &str, response: &str) -> String {
    hex_sha256(format!("{key}\0{response}").as_bytes())
}

impl Cache {
    pub(crate) fn publish(&self, db: &Connection) -> Result<usize> {
        let mut writes = 0;
        let mut stmt = db
            .prepare("SELECT directory FROM package_scope_cache_v1")
            .map_err(err)?;
        let old = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        for dir in old {
            if !self.entries.contains_key(&dir) {
                writes += db
                    .execute(
                        "DELETE FROM package_scope_cache_v1 WHERE directory=?1",
                        [dir],
                    )
                    .map_err(err)?;
            }
        }
        let mut put=db.prepare("INSERT INTO package_scope_cache_v1 VALUES(?1,?2,?3,?4)
            ON CONFLICT(directory) DO UPDATE SET input_sha=excluded.input_sha,
                response=excluded.response,receipt=excluded.receipt
            WHERE input_sha<>excluded.input_sha OR response<>excluded.response OR receipt<>excluded.receipt").map_err(err)?;
        for (dir, (key, response, hash)) in &self.entries {
            writes += put
                .execute(params![dir, key, response, hash])
                .map_err(err)?;
        }
        Ok(writes)
    }
}

type Inputs = BTreeMap<PathBuf, Vec<u8>>;

// Inspect only directories in the scanned workspace. A nested package
// owns its files even when it does not export any namespaces.
pub(crate) fn capture(root: &Path, files: &[FileStat]) -> Result<Inputs> {
    let mut visited = BTreeSet::new();
    let mut inputs = Inputs::new();
    for file in files {
        for dir in Path::new(&file.rel).ancestors().skip(1) {
            if !visited.insert(dir.to_owned()) {
                break;
            }
            let path = root.join(dir).join(".atto.pkg.toml");
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(err(e)),
                Ok(m) if !m.is_file() => return Err("expected regular package manifest".into()),
                _ => {}
            }
            if inputs.len() >= 1024 {
                return Err("too many package manifests".into());
            }
            inputs.insert(dir.to_owned(), read_bounded(&path, 8192)?);
        }
    }
    Ok(inputs)
}

fn decode(text: &str, bytes: &[u8]) -> Result<(String, Map)> {
    let mut lines = text.lines();
    let mut header = lines.next().ok_or("missing scope header")?.split('\t');
    if header.next() != Some("atto-index-scopes-v1")
        || header.next() != Some(hex_sha256(bytes).as_str())
    {
        return Err("scope map schema or manifest digest mismatch".into());
    }
    let package = header.next().ok_or("missing package identity")?;
    if header.next().is_some()
        || package.len() > 128
        || !package
            .rsplit_once('@')
            .is_some_and(|(n, v)| !n.is_empty() && !v.is_empty())
        || !package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@/+".contains(&b))
    {
        return Err("invalid resolved package identity".into());
    }
    let mut names = BTreeSet::new();
    let mut map = Map::new();
    for line in lines {
        let (ns, path) = line.split_once('\t').ok_or("invalid export")?;
        crate::facts::validate_unit_path(path)?;
        if map.len() >= 64
            || !path.ends_with(".atto")
            || path.len() > 256
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
            || ns.len() > 64
            || ns
                .split('.')
                .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            || !names.insert(ns)
            || map
                .insert(
                    path.to_owned(),
                    Scope {
                        package: package.into(),
                        namespace: ns.into(),
                    },
                )
                .is_some()
        {
            return Err("invalid or duplicate namespace export".into());
        }
    }
    Ok((package.to_owned(), map))
}

pub(crate) fn resolve(
    inputs: &Inputs,
    files: &[FileStat],
    attoc: &Path,
    scratch: &Path,
    db: &Connection,
    identity: &str,
    force: bool,
) -> Result<(Map, Cache)> {
    let mut cache = Cache::default();
    let mut lookup = db
        .prepare(
            "SELECT response,receipt FROM package_scope_cache_v1
        WHERE directory=?1 AND input_sha=?2 AND length(CAST(response AS BLOB))<=32768",
        )
        .map_err(err)?;
    let mut exports = Map::new();
    let mut identities = BTreeSet::new();
    let paths: BTreeSet<_> = files.iter().map(|f| f.rel.as_str()).collect();
    for (i, (dir, bytes)) in inputs.iter().enumerate() {
        let directory = dir.to_str().ok_or("non-UTF8 package root")?;
        let key = hex_sha256(
            &serde_json::to_vec(&(
                "atto-index-scopes-v1",
                identity,
                directory,
                hex_sha256(bytes),
            ))
            .map_err(err)?,
        );
        let cached = if force {
            None
        } else {
            lookup
                .query_row(params![directory, key], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()
                .map_err(err)?
                .filter(|(response, hash)| receipt(&key, response) == *hash)
        };
        let response = if let Some((text, _)) = cached {
            cache.hits += 1;
            text
        } else {
            let snapshot = scratch.join(format!("pkg{i}.toml"));
            let output = scratch.join(format!("pkg{i}.map"));
            fs::write(&snapshot, bytes).map_err(err)?;
            let mut cmd = Command::new(attoc);
            cmd.arg("--index-scopes").arg(&snapshot).arg(&output);
            let (status, diagnostics) = supervise(&mut cmd, COMPILER_DEADLINE).map_err(err)?;
            if !status.success() {
                return Err(format!(
                    "scope resolution failed for {}: {}",
                    dir.display(),
                    String::from_utf8_lossy(&diagnostics).trim()
                ));
            }
            read_text_bounded(&output, 32768)?
        };
        let (package, map) = decode(&response, bytes)?;
        if !identities.insert(package) {
            return Err("ambiguous package identity".into());
        }
        let hash = receipt(&key, &response);
        cache
            .entries
            .insert(directory.into(), (key, response, hash));
        for (rel, scope) in map {
            let path = dir.join(rel);
            let nearest = path.ancestors().skip(1).find(|p| inputs.contains_key(*p));
            let key = path
                .to_str()
                .ok_or("non-UTF8 export path")?
                .replace('\\', "/");
            if nearest != Some(dir.as_path())
                || !paths.contains(key.as_str())
                || exports.insert(key, scope).is_some()
            {
                return Err("missing, duplicate or nested-package export".into());
            }
        }
    }
    Ok((exports, cache))
}

pub(crate) fn current(db: &Connection) -> Result<Map> {
    let mut st=db.prepare("SELECT u.path,p.package,p.namespace FROM diagnostic_exports p JOIN units u ON p.unit_id=u.id").map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                Scope {
                    package: r.get(1)?,
                    namespace: r.get(2)?,
                },
            ))
        })
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

pub(crate) fn publish(
    db: &Connection,
    prior: &Map,
    next: &Map,
    paths: &BTreeSet<&str>,
) -> Result<usize> {
    let mut n = 0;
    for &path in paths {
        if let Some(scope) = next.get(path) {
            let uid: i64 = db
                .query_row("SELECT id FROM units WHERE path=?1", [path], |r| r.get(0))
                .map_err(err)?;
            n+=db.execute("INSERT INTO diagnostic_exports(unit_id,package,namespace)
                VALUES(?1,?2,?3)
                ON CONFLICT(unit_id) DO UPDATE SET package=excluded.package,namespace=excluded.namespace
                WHERE package<>excluded.package OR namespace<>excluded.namespace",
                params![uid,scope.package,scope.namespace]).map_err(err)?;
        } else if prior.contains_key(path) {
            n+=db.execute("DELETE FROM diagnostic_exports WHERE unit_id=(SELECT id FROM units WHERE path=?1)",[path]).map_err(err)?;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_map_is_bound_and_unique() {
        let h = format!(
            "atto-index-scopes-v1\t{}\torg.example@1.0.0\n",
            hex_sha256(b"one")
        );
        let good = format!("{h}db.read\tsrc/a.atto\n");
        assert_eq!(
            decode(&good, b"one").unwrap().1["src/a.atto"].namespace,
            "db.read"
        );
        assert!(decode(&good, b"two").is_err());
        for line in [
            "db.read\tb.atto",
            "other\tsrc/a.atto",
            "other\t../x.atto",
            "a..b\tz.atto",
        ] {
            assert!(decode(&format!("{good}{line}"), b"one").is_err());
        }
    }

    #[test]
    fn relabel_is_atomic_and_does_not_rewrite_unit_or_sites() {
        use crate::{
            diagnostics, facts,
            ingest::{refresh_with_exports, PreparedUnit},
            mcp,
            store::Store,
        };
        use serde_json::json;
        let mut db = Store::open_memory().unwrap();
        let source="fnc scale(int x): int {\n return (x + 1) * 2;\n}\nfnc main(): int { return scale(2); }";
        let unit = facts::parse(include_str!("../tests/fixtures/checked_overflow.jsonl")).unwrap();
        let prepared = PreparedUnit {
            unit,
            source: source.into(),
            size: source.len() as i64,
            mtime_ns: 0,
        };
        let map = |ns: &str| {
            Map::from([(
                "main.atto".into(),
                Scope {
                    package: "org.demo@1.2.3".into(),
                    namespace: ns.into(),
                },
            )])
        };
        let (_, _, g, _) =
            refresh_with_exports(&mut db, 0, &[prepared], &[], Some("one"), &map("old")).unwrap();
        let query = |s: &Store, ns: &str| {
            mcp::call_tool(
                s,
                None,
                diagnostics::TOOL,
                &json!({"code":"E_INT_OVERFLOW","package":"org.demo@1.2.3","namespace":ns}),
            )
            .unwrap()
        };
        assert_eq!(query(&db, "old")["items"].as_array().unwrap().len(), 2);
        for table in [
            "units",
            "unit_fact_receipts",
            "diagnostic_sites",
            "diagnostic_members",
        ] {
            for op in ["INSERT", "UPDATE", "DELETE"] {
                db.conn.execute_batch(&format!("CREATE TEMP TRIGGER forbid_{table}_{op} BEFORE {op} ON {table} BEGIN SELECT RAISE(ABORT,'rewritten'); END;")).unwrap();
            }
        }
        let (writes, _, g2, impact) =
            refresh_with_exports(&mut db, g, &[], &[], Some("one"), &map("new")).unwrap();
        assert_eq!((writes, g2), (1, g + 1));
        assert_eq!(impact["scope_count"], 2);
        assert_eq!(query(&db, "old")["items"], json!([]));
        assert_eq!(query(&db, "new")["items"][0]["namespace"], "new");
        assert!(mcp::call_tool(
            &db,
            None,
            diagnostics::TOOL,
            &json!({"code":"E_INT_OVERFLOW","generation":g})
        )
        .is_err());
        let n = db.conn.total_changes();
        assert_eq!(
            refresh_with_exports(&mut db, g2, &[], &[], Some("one"), &map("new"))
                .unwrap()
                .2,
            g2
        );
        assert_eq!(db.conn.total_changes(), n);
        let mut broken = map("changed");
        broken.insert("z.atto".into(), broken["main.atto"].clone());
        assert!(refresh_with_exports(&mut db, g2, &[], &[], Some("one"), &broken).is_err());
        assert_eq!(db.generation().unwrap(), g2);
        assert_eq!(query(&db, "new")["items"][0]["namespace"], "new");
        refresh_with_exports(&mut db, g2, &[], &[], Some("one"), &Map::new()).unwrap();
        assert_eq!(query(&db, "new")["items"], json!([]));
    }

    #[cfg(unix)]
    #[test]
    fn warm_manifests_launch_no_resolvers_and_one_edit_launches_one() {
        use crate::{
            store::Store,
            update::{scan, ScratchDir},
        };
        use std::os::unix::fs::PermissionsExt;
        let root = ScratchDir::new("scopes-test").unwrap();
        let mut db = Store::open_memory().unwrap();
        let compiler = root.path().join("resolver");
        let mut script = String::from("#!/bin/sh\nset -eu\ncase \"$(cat \"$2\")\" in\n");
        for name in ["a", "b", "changed"] {
            let sha = hex_sha256(name.as_bytes());
            script.push_str(&format!("{name}) printf 'atto-index-scopes-v1\\t{sha}\\torg.{name}@1.0.0\\nworker\\tentry.atto\\n' > \"$3\";;\n"));
        }
        script.push_str("*) exit 2;;\nesac\n");
        fs::write(&compiler, script).unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
        for dir in ["a", "b"] {
            let folder = root.path().join(dir);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("entry.atto"), "").unwrap();
            fs::write(folder.join(".atto.pkg.toml"), dir).unwrap();
        }
        let files = scan(root.path()).unwrap();
        let run = |db: &Connection, attoc: &Path, id: &str, force| {
            let tmp = ScratchDir::new("map").unwrap();
            let inputs = capture(root.path(), &files)?;
            resolve(&inputs, &files, attoc, tmp.path(), db, id, force)
        };
        let (_, cold) = run(&db.conn, &compiler, "one", false).unwrap();
        assert_eq!(cold.hits, 0);
        assert_eq!(cold.publish(&db.conn).unwrap(), 2);
        let absent = root.path().join("no-compiler");
        let n = db.conn.total_changes();
        let (labels, warm) = run(&db.conn, &absent, "one", false).unwrap();
        assert_eq!(labels.len(), 2);
        assert_eq!(warm.hits, 2);
        assert_eq!(warm.publish(&db.conn).unwrap(), 0);
        assert_eq!(n, db.conn.total_changes());
        assert!(run(&db.conn, &absent, "one", true).is_err());
        assert!(run(&db.conn, &absent, "two", false).is_err());
        fs::write(root.path().join("a/.atto.pkg.toml"), "changed").unwrap();
        let (labels, edited) = run(&db.conn, &compiler, "one", false).unwrap();
        assert_eq!(edited.hits, 1);
        assert_eq!(labels["a/entry.atto"].package, "org.changed@1.0.0");
        // No units exist, so export publication fails after the cache write.
        assert!(
            crate::ingest::refresh_cached(&mut db, 0, &[], &[], Some("one"), &labels, &edited)
                .is_err()
        );
        assert_eq!(db.generation().unwrap(), 0);
        assert!(run(&db.conn, &absent, "one", false).is_err());
        assert_eq!(edited.publish(&db.conn).unwrap(), 1);
        db.conn
            .execute(
                "UPDATE package_scope_cache_v1 SET response='broken' WHERE directory='a'",
                [],
            )
            .unwrap();
        let (_, repaired) = run(&db.conn, &compiler, "one", false).unwrap();
        assert_eq!(repaired.hits, 1);
        assert_eq!(repaired.publish(&db.conn).unwrap(), 1);
        let tmp = ScratchDir::new("map").unwrap();
        assert!(resolve(
            &capture(root.path(), &files).unwrap(),
            &[],
            &absent,
            tmp.path(),
            &db.conn,
            "one",
            false
        )
        .is_err());
        fs::remove_file(root.path().join("b/.atto.pkg.toml")).unwrap();
        let (_, pruned) = run(&db.conn, &absent, "one", false).unwrap();
        assert_eq!(pruned.hits, 1);
        assert_eq!(pruned.publish(&db.conn).unwrap(), 1);
    }
}
