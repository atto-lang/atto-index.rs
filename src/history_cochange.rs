//! What usually changes together, counted from the history store.
//!
//! An association, not a dependency: it is reported as `statistical` and is
//! kept out of `hist suspects`, which it was not shown to improve
//! (docs/CHANGE_HISTORY_RFC.md, "What H3 implements").
use std::path::Path;

use rusqlite::params;
use serde_json::{json, Value};

use crate::history::{self, HistoryStore};
use crate::{err, Result};

pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 1_000;
/// Commits changing more than this say little about any one pair.
const MAX_SIZE: i64 = 30;
/// Seen together once is a coincidence.
const MIN_SUPPORT: i64 = 2;

/// (sha, item) pairs: files with a change that is not only layout.
const FILES: &str = "SELECT DISTINCT sha, coalesce(new_path, old_path) AS item FROM hunks
  WHERE whitespace_only = 0 AND generated = 0";
/// Functions whose change was more than formatting or a move.
const FUNCTIONS: &str = "SELECT DISTINCT sha, fn_key AS item FROM fn_changes
  WHERE change <> 'moved' AND aspects <> '[\"formatting\"]'";

/// Files that change with `PATH`, or functions that change with
/// `UNIT::NAME/ARITY`.
pub fn cochange(store: &HistoryStore, item: &str, limit: usize) -> Result<Value> {
    if limit == 0 || limit > MAX_LIMIT {
        return Err(format!("limit must be in 1..={MAX_LIMIT}"));
    }
    let function = item.contains("::");
    if !function {
        history::check_path(item)?;
    }
    let sql = format!(
        "WITH touched AS ({}),
           sized AS (SELECT sha FROM touched GROUP BY sha HAVING count(*) <= ?2),
           kept AS (SELECT t.sha, t.item FROM touched t JOIN sized USING (sha)),
           mine AS (SELECT sha FROM kept WHERE item = ?1)
         SELECT k.item, count(*) AS support,
                (SELECT count(*) FROM mine), (SELECT count(*) FROM kept o WHERE o.item = k.item)
         FROM kept k JOIN mine USING (sha) WHERE k.item <> ?1
         GROUP BY k.item HAVING support >= ?3
         ORDER BY support DESC, 4, k.item",
        if function { FUNCTIONS } else { FILES }
    );
    let share = |n: i64, of: i64| (n as f64 / of as f64 * 1000.0).round() / 1000.0;
    let mut st = store.conn().prepare(&sql).map_err(err)?;
    let rows = st
        .query_map(params![item, MAX_SIZE, MIN_SUPPORT], |r| {
            let (name, support): (String, i64) = (r.get(0)?, r.get(1)?);
            let (mine, theirs): (i64, i64) = (r.get(2)?, r.get(3)?);
            Ok(json!({
                "with": name,
                "support": support,
                // How often it came along when `item` changed, and the reverse.
                "confidence": share(support, mine),
                "reverse_confidence": share(support, theirs),
                "basis": "statistical", "certainty": "MAY",
            }))
        })
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    let (usable, all): (i64, i64) = store
        .conn()
        .query_row(
            &format!(
                "WITH touched AS ({}),
                   mine AS (SELECT sha FROM touched WHERE item = ?1)
                 SELECT (SELECT count(*) FROM mine WHERE
                           (SELECT count(*) FROM touched t WHERE t.sha = mine.sha) <= ?2),
                        (SELECT count(*) FROM mine)",
                if function { FUNCTIONS } else { FILES }
            ),
            params![item, MAX_SIZE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    let mut gaps = vec![json!(
        "changing together is an association: it does not say that one depends on the other"
    )];
    if all == 0 {
        gaps.push(json!(if function {
            "no recorded change of this function: check its key with `hist fn`, and run `hist facts`"
        } else {
            "no recorded change of this path; earlier names of a renamed file are separate"
        }));
    }
    Ok(json!({
        "query": "hist cochange",
        "item": item,
        "indexed_head": store.indexed_head()?,
        "commits": all,
        "commits_counted": usable,
        "max_commit_size": MAX_SIZE,
        "min_support": MIN_SUPPORT,
        "limit": limit,
        "candidates": rows.len(),
        "truncated": rows.len() > limit,
        "changes_with": rows.into_iter().take(limit).collect::<Vec<_>>(),
        "gaps": gaps,
    }))
}

pub fn cochange_in_repo(repo: &Path, db: &Path, item: &str, limit: usize) -> Result<Value> {
    let store = HistoryStore::open_readonly(db)?;
    let mut v = cochange(&store, item, limit)?;
    history::annotate_staleness(repo, &mut v);
    Ok(v)
}
