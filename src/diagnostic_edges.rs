//! Candidate diagnostic index. Caller supplies resolved scope and revision evidence.
use crate::{err, Result};
use rusqlite::{params, Connection, TransactionBehavior};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub file: String,
    pub line: u32,
    pub code: String,
    pub relationship: String,
}

pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS diagnostic_edges_v1 (
        package TEXT NOT NULL, namespace TEXT NOT NULL, revision TEXT NOT NULL,
        file TEXT NOT NULL, line INTEGER NOT NULL CHECK(line > 0),
        code TEXT NOT NULL, relationship TEXT NOT NULL,
        PRIMARY KEY(package,namespace,revision,file,line,code,relationship)
    );
    CREATE INDEX IF NOT EXISTS diagnostic_edges_reverse_v1
      ON diagnostic_edges_v1(code,package,namespace,revision,file,line);
    CREATE INDEX IF NOT EXISTS diagnostic_edges_location_v1
      ON diagnostic_edges_v1(package,revision,file,line,namespace);",
    )
    .map_err(err)
}

/// Replace a complete candidate scope for one revision, not other scopes or revisions.
/// The caller must establish completeness and freshness before production publication.
pub fn replace_scope(
    db: &mut Connection,
    package: &str,
    namespace: &str,
    revision: &str,
    edges: &[Edge],
) -> Result<()> {
    if [package, namespace, revision].iter().any(|s| {
        s.trim().is_empty() || s.trim() != *s || s.len() > 512 || s.chars().any(char::is_control)
    }) || edges.len() > 100_000
    {
        return Err("invalid diagnostic scope or edge budget".into());
    }
    for edge in edges {
        crate::facts::validate_unit_path(&edge.file)?;
        if edge.line == 0
            || edge.file.len() > 512
            || edge.code.trim().is_empty()
            || edge.code.trim() != edge.code
            || edge.code.chars().any(char::is_control)
            || edge.code.len() > 256
            || !matches!(
                edge.relationship.as_str(),
                "defines"
                    | "emits"
                    | "may_trigger"
                    | "propagates"
                    | "handles"
                    | "translates"
                    | "tests"
            )
        {
            return Err("invalid diagnostic edge".into());
        }
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    // Compare canonical edge sets before writing; duplicate input is immaterial.
    let desired: std::collections::BTreeSet<_> = edges
        .iter()
        .map(|e| {
            (
                e.file.clone(),
                e.line,
                e.code.clone(),
                e.relationship.clone(),
            )
        })
        .collect();
    let existing: std::collections::BTreeSet<(String, u32, String, String)> = {
        let mut stmt = tx.prepare("SELECT file,line,code,relationship FROM diagnostic_edges_v1 WHERE package=?1 AND namespace=?2 AND revision=?3").map_err(err)?;
        let rows = stmt
            .query_map(params![package, namespace, revision], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    if desired == existing {
        return tx.commit().map_err(err);
    }
    {
        let mut del=tx.prepare("DELETE FROM diagnostic_edges_v1 WHERE package=?1 AND namespace=?2 AND revision=?3 AND file=?4 AND line=?5 AND code=?6 AND relationship=?7").map_err(err)?;
        for (file, line, code, rel) in existing.difference(&desired) {
            del.execute(params![package, namespace, revision, file, line, code, rel])
                .map_err(err)?;
        }
        let mut ins = tx
            .prepare("INSERT INTO diagnostic_edges_v1 VALUES (?1,?2,?3,?4,?5,?6,?7)")
            .map_err(err)?;
        for (file, line, code, rel) in desired.difference(&existing) {
            ins.execute(params![package, namespace, revision, file, line, code, rel])
                .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}

pub fn codes_at(
    db: &Connection,
    package: &str,
    revision: &str,
    file: &str,
    line: u32,
) -> Result<Vec<String>> {
    let mut stmt = db.prepare("SELECT DISTINCT code FROM diagnostic_edges_v1 WHERE package=?1 AND revision=?2 AND file=?3 AND line=?4 ORDER BY code LIMIT 1001").map_err(err)?;
    let rows = stmt
        .query_map(params![package, revision, file, line], |r| r.get(0))
        .map_err(err)?;
    let result: Vec<String> = rows.collect::<rusqlite::Result<_>>().map_err(err)?;
    if result.len() > 1000 {
        return Err("diagnostic result budget exceeded".into());
    }
    Ok(result)
}

pub fn locations(
    db: &Connection,
    package: &str,
    revision: &str,
    code: &str,
) -> Result<Vec<(String, String, u32, String)>> {
    let mut stmt = db.prepare("SELECT namespace,file,line,relationship FROM diagnostic_edges_v1 WHERE package=?1 AND revision=?2 AND code=?3 ORDER BY namespace,file,line,relationship LIMIT 1001").map_err(err)?;
    let rows = stmt
        .query_map(params![package, revision, code], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map_err(err)?;
    let result: Vec<_> = rows.collect::<rusqlite::Result<_>>().map_err(err)?;
    if result.len() > 1000 {
        return Err("diagnostic result budget exceeded".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_replacement_preserves_other_namespaces() {
        let mut db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        let edge = |code: &str| Edge {
            file: "a.atto".into(),
            line: 1,
            code: code.into(),
            relationship: "emits".into(),
        };
        replace_scope(&mut db, "pkg", "a", "rev", &[edge("E_A"), edge("E_B")]).unwrap();
        replace_scope(&mut db, "pkg", "b", "rev", &[edge("E_A")]).unwrap();
        let before = db.total_changes();
        replace_scope(
            &mut db,
            "pkg",
            "a",
            "rev",
            &[edge("E_B"), edge("E_A"), edge("E_A")],
        )
        .unwrap();
        assert_eq!(db.total_changes(), before);
        assert_eq!(
            codes_at(&db, "pkg", "rev", "a.atto", 1).unwrap(),
            vec!["E_A", "E_B"]
        );
        assert_eq!(locations(&db, "pkg", "rev", "E_A").unwrap().len(), 2);
        replace_scope(&mut db, "pkg", "a", "rev", &[]).unwrap();
        assert_eq!(locations(&db, "pkg", "rev", "E_A").unwrap().len(), 1);
        assert!(locations(&db, "pkg", "rev", "E_B").unwrap().is_empty());
    }
}
