//! Optional manifest-entry scope labels. They confer no import authority.
use crate::{
    compiler_watchdog::{supervise, COMPILER_DEADLINE},
    diagnostic_scope::Scope,
    err,
    update::{hex_sha256, read_bounded, read_text_bounded, FileStat},
    Result,
};
use rusqlite::{params, Connection};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) type Map = BTreeMap<String, Scope>;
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

fn decode(text: &str, bytes: &[u8]) -> Result<Map> {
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
    Ok(map)
}

pub(crate) fn resolve(
    inputs: &Inputs,
    files: &[FileStat],
    attoc: &Path,
    scratch: &Path,
) -> Result<Map> {
    let mut exports = Map::new();
    let mut identities = BTreeSet::new();
    let paths: BTreeSet<_> = files.iter().map(|f| f.rel.as_str()).collect();
    for (i, (dir, bytes)) in inputs.iter().enumerate() {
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
        let map = decode(&read_text_bounded(&output, 32768)?, bytes)?;
        if let Some(scope) = map.values().next() {
            if !identities.insert(scope.package.clone()) {
                return Err("ambiguous package identity".into());
            }
        }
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
    Ok(exports)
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
            decode(&good, b"one").unwrap()["src/a.atto"].namespace,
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
}
