//! Host-side planner for compiler-resolved scopes. No dependency completeness claim.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Scope {
    pub package: String,
    pub namespace: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Dimension {
    Source,
    Interface,
    Implementation,
    Diagnostics,
    Ownership,
    Effects,
    Lookup,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Dependency {
    pub provider: Scope,
    pub consumed: Dimension,
    pub consumer: Scope,
}

/// Select direct consumers of changed dimensions. Downstream propagation requires
/// recomputing their fingerprints; this function deliberately does not guess them.
/// Incomplete evidence conservatively selects every known scope.
pub fn plan(
    known: &BTreeSet<Scope>,
    changes: &BTreeMap<Scope, BTreeSet<Dimension>>,
    dependencies: &[Dependency],
    complete: bool,
) -> BTreeSet<Scope> {
    if changes.is_empty() {
        return BTreeSet::new();
    }
    if !complete {
        return known.iter().chain(changes.keys()).cloned().collect();
    }
    let mut selected: BTreeSet<_> = changes.keys().cloned().collect();
    for edge in dependencies {
        if changes
            .get(&edge.provider)
            .is_some_and(|d| d.contains(&edge.consumed))
        {
            selected.insert(edge.consumer.clone());
        }
    }
    selected
}

/// Conservative closure for cases where downstream fingerprints cannot yet be
/// recomputed. Cycles terminate and unrelated scopes remain untouched.
pub fn conservative_closure(
    seeds: &BTreeSet<Scope>,
    dependencies: &[Dependency],
) -> BTreeSet<Scope> {
    let mut reverse = BTreeMap::<&Scope, BTreeSet<&Scope>>::new();
    for edge in dependencies {
        reverse
            .entry(&edge.provider)
            .or_default()
            .insert(&edge.consumer);
    }
    let mut seen = seeds.clone();
    let mut queue: VecDeque<_> = seeds.iter().cloned().collect();
    while let Some(scope) = queue.pop_front() {
        if let Some(consumers) = reverse.get(&scope) {
            for consumer in consumers {
                if seen.insert((*consumer).clone()) {
                    queue.push_back((*consumer).clone());
                }
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope(package: &str) -> Scope {
        Scope {
            package: package.into(),
            namespace: "worker".into(),
        }
    }

    #[test]
    fn diagnostic_changes_do_not_select_interface_only_consumers() {
        let a = scope("a");
        let b = scope("b");
        let c = scope("c");
        let known = BTreeSet::from([a.clone(), b.clone(), c.clone()]);
        let edges = [
            Dependency {
                provider: a.clone(),
                consumed: Dimension::Interface,
                consumer: b.clone(),
            },
            Dependency {
                provider: a.clone(),
                consumed: Dimension::Diagnostics,
                consumer: c.clone(),
            },
        ];
        let changes = BTreeMap::from([(a.clone(), BTreeSet::from([Dimension::Diagnostics]))]);
        assert_eq!(plan(&known, &changes, &edges, true), BTreeSet::from([a, c]));
        assert_eq!(plan(&known, &changes, &edges, false), known);
        assert!(plan(&known, &BTreeMap::new(), &edges, false).is_empty());
    }
}

pub type Fingerprints = BTreeMap<Dimension, String>;

/// Compare compiler-supplied fingerprints; absent dimensions are not evidence
/// of equivalence. A caller must separately establish manifest completeness.
pub fn changed_dimensions(old: &Fingerprints, new: &Fingerprints) -> BTreeSet<Dimension> {
    [
        Dimension::Source,
        Dimension::Interface,
        Dimension::Implementation,
        Dimension::Diagnostics,
        Dimension::Ownership,
        Dimension::Effects,
        Dimension::Lookup,
    ]
    .into_iter()
    .filter(|d| match (old.get(d), new.get(d)) {
        (Some(a), Some(b)) => a != b,
        _ => true,
    })
    .collect()
}

#[cfg(test)]
mod fingerprint_tests {
    use super::*;
    #[test]
    fn missing_evidence_is_not_equivalence() {
        let old = Fingerprints::from([(Dimension::Interface, "same".into())]);
        let mut new = old.clone();
        new.insert(Dimension::Diagnostics, "changed".into());
        let changed = changed_dimensions(&old, &new);
        assert!(!changed.contains(&Dimension::Interface));
        assert!(changed.contains(&Dimension::Diagnostics));
        assert!(changed.contains(&Dimension::Ownership));
    }
}

// A scope may span files. Compare by qualified declaration first, then union
// changed dimensions, retaining both sides of moves and deleted declarations.
use crate::{err, Result};
use rusqlite::Connection;
use serde_json::{json, Value};

type Members = BTreeMap<(Scope, String), Fingerprints>;
const FIELDS: [(&str, Dimension); 7] = [
    ("source", Dimension::Source),
    ("diagnostics", Dimension::Diagnostics),
    ("interface", Dimension::Interface),
    ("implementation", Dimension::Implementation),
    ("ownership", Dimension::Ownership),
    ("effects", Dimension::Effects),
    ("lookup", Dimension::Lookup),
];

pub(crate) fn members(db: &Connection, paths: &BTreeSet<&str>) -> Result<Members> {
    let mut out = Members::new();
    let mut st = db
        .prepare(
            "SELECT m.package,m.namespace,m.decl,m.fingerprints
        FROM units u JOIN diagnostic_resolved_members m ON u.id=m.unit_id
        WHERE u.path=?1 AND m.decl<>''",
        )
        .map_err(err)?;
    for path in paths {
        let mut rows = st.query([*path]).map_err(err)?;
        while let Some(r) = rows.next().map_err(err)? {
            let scope = Scope {
                package: r.get(0).map_err(err)?,
                namespace: r.get(1).map_err(err)?,
            };
            let v: Value =
                serde_json::from_str(&r.get::<_, String>(3).map_err(err)?).map_err(err)?;
            let mut hashes = Fingerprints::new();
            for (k, d) in FIELDS {
                if let Some(h) = v[k].as_str() {
                    hashes.insert(d, crate::error_query::digest(h)?.to_owned());
                }
            }
            out.insert((scope, r.get(2).map_err(err)?), hashes);
        }
    }
    Ok(out)
}

// Capture the edges on both sides of a replacement. Looking at just
// the new graph loses the callers of deleted and retargeted declarations.
#[derive(Default)]
pub(crate) struct Calls {
    edges: BTreeSet<(String, String, i64, i64)>,
    truncated: bool,
}

pub(crate) fn exact_calls(db: &Connection, paths: &BTreeSet<&str>) -> Result<Calls> {
    let mut calls = Calls::default();
    let mut budget = 65_536i64;
    let mut stmt = db
        .prepare(
            "SELECT c.fn,c.callee,c.line,c.col
        FROM calls c INDEXED BY diagnostic_exact_callers
        WHERE c.unit_id=(SELECT id FROM units WHERE path=?1)
          AND c.call_kind='call' AND c.certainty='EXACT' AND c.line>0
        ORDER BY c.callee,c.fn,c.line,c.col LIMIT ?2",
        )
        .map_err(err)?;
    for path in paths {
        let mut rows = stmt
            .query(rusqlite::params![path, budget + 1])
            .map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let caller: String = row.get(0).map_err(err)?;
            let target: String = row.get(1).map_err(err)?;
            if budget == 0 || caller.len() > 768 || target.len() > 768 {
                calls.truncated = true;
                return Ok(calls);
            }
            budget -= 1;
            calls.edges.insert((
                caller,
                target,
                row.get(2).map_err(err)?,
                row.get(3).map_err(err)?,
            ));
        }
    }
    Ok(calls)
}

// Positive evidence of a changed contract is kept separate from unknown
// dimensions. Neither this list nor a missing edge licenses compilation reuse.
fn contract_delta(
    before: &Members,
    after: &Members,
    old: &Calls,
    new: &Calls,
    reset: bool,
) -> Value {
    let mut roots = BTreeSet::new();
    let mut details = Vec::new();
    let keys: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let mut count = 0;
    for key in keys {
        let (state, fields) = match (before.get(key), after.get(key)) {
            (Some(_), None) => ("removed", vec![]),
            (None, Some(_)) => ("added", vec![]),
            (Some(_), Some(_)) if reset => ("identity_reset", vec![]),
            (Some(a), Some(b)) => {
                let changed: Vec<_> = FIELDS
                    .iter()
                    .filter(|(_, d)| *d != Dimension::Source && a.get(d) != b.get(d))
                    .map(|(k, _)| *k)
                    .collect();
                if changed.is_empty() {
                    continue;
                }
                ("changed", changed)
            }
            _ => continue,
        };
        count += 1;
        roots.insert(key.1.clone());
        if details.len() < 128 {
            details.push(json!({"package":key.0.package,"namespace":key.0.namespace,
                "declaration":key.1,"state":state,"changed_fields":fields}));
        }
    }
    let mut rewired = BTreeSet::new();
    for (caller, _, _, _) in old.edges.symmetric_difference(&new.edges) {
        rewired.insert(caller.clone());
    }
    roots.extend(rewired.iter().cloned());
    let mut reverse = BTreeMap::<&String, BTreeSet<&String>>::new();
    for (caller, target, _, _) in old.edges.union(&new.edges) {
        reverse.entry(target).or_default().insert(caller);
    }
    let mut found = BTreeSet::new();
    let mut queue: VecDeque<_> = roots.iter().cloned().collect();
    while let Some(key) = queue.pop_front() {
        if let Some(callers) = reverse.get(&key) {
            for &caller in callers {
                if !roots.contains(caller) && found.insert(caller.clone()) {
                    queue.push_back(caller.clone());
                }
            }
        }
    }
    // The same declaration may have moved. Include both owners and distinguish
    // missing labels from an empty set of affected namespaces.
    let mut scopes = BTreeSet::new();
    let mut mapped = BTreeSet::new();
    let mut unknown = false;
    for (scope, decl) in before.keys().chain(after.keys()) {
        if roots.contains(decl) || found.contains(decl) {
            if scope.package.is_empty() || scope.namespace.is_empty() {
                unknown = true;
            } else {
                mapped.insert(decl);
                scopes.insert(scope);
            }
        }
    }
    let affected: Vec<_> = scopes.iter().take(128)
        .map(|s| json!({"package":s.package,"namespace":s.namespace})).collect();
    json!({"affected_scopes":affected,"affected_scope_count":scopes.len(),
        "unresolved_scope":unknown || mapped.len() != roots.len() + found.len(),
        "declarations":details,"declaration_count":count,
        "changed_callers":rewired.iter().take(128).collect::<Vec<_>>(),
        "upstream_callers":found.iter().take(128).collect::<Vec<_>>(),
        "truncated":old.truncated||new.truncated||scopes.len()>128||count>128||rewired.len()>128||found.len()>128,
        "complete":false})
}

/// Impact report only. No absent dependency is used to license compiler reuse.
pub(crate) fn impact(
    db: &Connection,
    base: i64,
    before: &Members,
    after: &Members,
    old_calls: &Calls,
    new_calls: &Calls,
    reset: bool,
    manifest: bool,
) -> Result<Value> {
    let mut changed = BTreeMap::<Scope, BTreeSet<Dimension>>::new();
    let mut roots = BTreeSet::new();
    for key in before.keys().chain(after.keys()) {
        let dims = match (before.get(key), after.get(key)) {
            (Some(a), Some(b)) if !reset => changed_dimensions(a, b),
            _ => FIELDS.iter().map(|(_, d)| *d).collect(),
        };
        if !dims.is_empty() {
            roots.insert(key.1.clone());
            changed.entry(key.0.clone()).or_default().extend(dims);
        }
    }
    let mut consumers = BTreeSet::new();
    let mut truncated = false;
    if manifest && !reset {
        // Walk the old manifest before it becomes stale. Deleted targets still
        // have consumers. A visited set prevents cycles from amplifying work.
        let mut queue: VecDeque<_> = roots.iter().cloned().collect();
        let mut reverse=db.prepare("SELECT DISTINCT owner FROM dep_consumed_v1 WHERE target=?1 ORDER BY owner LIMIT 4097").map_err(err)?;
        let mut budget = 65536usize;
        'walk: while let Some(target) = queue.pop_front() {
            if budget == 0 {
                truncated = true;
                break;
            }
            budget -= 1;
            let mut rows = reverse.query([target]).map_err(err)?;
            let mut degree = 0;
            while let Some(row) = rows.next().map_err(err)? {
                degree += 1;
                if degree > 4096 || budget == 0 {
                    truncated = true;
                    break 'walk;
                }
                budget -= 1;
                let owner: String = row.get(0).map_err(err)?;
                if !roots.contains(&owner) && consumers.insert(owner.clone()) {
                    queue.push_back(owner);
                }
            }
        }
    }
    let scopes: Vec<_> = changed
        .iter()
        .take(128)
        .map(|(scope, dims)| {
            let labels: Vec<_> = FIELDS
                .iter()
                .filter(|(_, d)| dims.contains(d))
                .map(|(k, _)| *k)
                .collect();
            json!({"package":scope.package,"namespace":scope.namespace,"changed_or_unknown":labels})
        })
        .collect();
    Ok(
        json!({"base_generation":base,"scopes":scopes,"scope_count":changed.len(),
        "contract_delta":contract_delta(before,after,old_calls,new_calls,reset),
        "prior_manifest":manifest && !reset,"candidate_consumers":consumers.iter().take(128).collect::<Vec<_>>(),
        "truncated":truncated||changed.len()>128||consumers.len()>128,"complete":false}),
    )
}
