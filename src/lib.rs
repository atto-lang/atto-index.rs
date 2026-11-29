use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{collections::{HashSet, VecDeque}, path::Path, time::Duration};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error> {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.into()).into()
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delta {
    pub schema: u32,
    pub config: String,
    pub base_generation: i64,
    pub units: Vec<Unit>,
    pub deleted: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub id: String,
    pub fingerprint: String,
    pub dependencies: Vec<Dependency>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency { pub target: String, pub fingerprint: String }
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node { pub id: String, pub kind: String, pub name: String, pub evidence: String }
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub source: String, pub target: String, pub kind: String,
    pub certainty: String, pub evidence: String,
}
#[derive(Debug, Serialize)]
pub struct Status { pub schema: u32, pub config: String, pub generation: i64 }
#[derive(Debug, Serialize)]
pub struct Paths {
    pub snapshot: Status,
    pub paths: Vec<Vec<Edge>>,
    pub truncated: bool,
    pub examined_edges: usize,
    pub semantics: &'static str,
}
#[derive(Debug, Serialize)]
pub struct Affected {
    pub snapshot: Status,
    pub units: Vec<String>,
    pub truncated: bool,
}
#[derive(Debug, Serialize)]
pub struct Related {
    pub snapshot: Status,
    pub edges: Vec<Edge>,
    pub truncated: bool,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub config: String,
    pub units: Vec<Dependency>,
}
#[derive(Debug, Serialize)]
pub struct Freshness {
    pub snapshot: Status,
    pub matches_manifest: bool,
    pub config_matches: bool,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub semantics: &'static str,
}
#[derive(Debug, Serialize)]
pub struct FindResult {
    pub snapshot: Status,
    pub nodes: Vec<Node>,
    pub truncated: bool,
}
pub struct Index { db: Connection, runtime: Option<Connection> }

fn nonempty(s: &str) -> Result<()> {
    if s.trim().is_empty() || s.contains('\0') { return Err(invalid("empty or invalid identifier")); }
    Ok(())
}
impl Index {
    pub fn initialize(path: &Path, config: &str) -> Result<Self> {
        nonempty(config)?;
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        db.pragma_update(None, "trusted_schema", "OFF")?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute("INSERT OR IGNORE INTO meta VALUES(1,1,?1,0)", [config])?;
        let status = read_status(&tx)?;
        if status.config != config { return Err(invalid("configuration mismatch")); }
        tx.commit()?;
        Ok(Self { db, runtime: None })
    }
    pub fn open(path: &Path, write: bool) -> Result<Self> {
        let flags = if write { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
        let db = Connection::open_with_flags(path, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        db.pragma_update(None, "trusted_schema", "OFF")?;
        if !write { db.pragma_update(None, "query_only", "ON")?; }
        read_status(&db)?;
        Ok(Self { db, runtime: None })
    }
    pub fn status(&self) -> Result<Status> { read_status(&self.db) }
    /// Compare against a complete, caller-supplied compiler manifest. This
    /// scans only unit metadata, never the semantic graph or workspace files.
    /// It cannot authenticate the supplied fingerprints or their completeness.
    pub fn freshness(&mut self, manifest: &Manifest) -> Result<Freshness> {
        use std::collections::BTreeMap;
        nonempty(&manifest.config)?;
        if manifest.units.len() > 100000 { return Err(invalid("manifest budget exceeded")); }
        let mut expected = BTreeMap::new();
        for unit in &manifest.units {
            nonempty(&unit.target)?; nonempty(&unit.fingerprint)?;
            if expected.insert(unit.target.clone(), unit.fingerprint.clone()).is_some() {
                return Err(invalid("duplicate manifest unit"));
            }
        }
        let tx = self.db.transaction()?;
        let snapshot = read_status(&tx)?;
        let config_matches = snapshot.config == manifest.config;
        let mut added = Vec::new();
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        if config_matches {
            let mut stmt = tx.prepare("SELECT id,fingerprint FROM units ORDER BY id")?;
            let mut rows = stmt.query([])?;
            let mut count = 0;
            while let Some(row) = rows.next()? {
                count += 1;
                if count > 100000 { return Err(invalid("stored unit budget exceeded")); }
                let id: String = row.get(0)?;
                let old: String = row.get(1)?;
                match expected.remove(&id) {
                    None => removed.push(id),
                    Some(new) if new != old => changed.push(id),
                    Some(_) => {}
                }
            }
            added.extend(expected.into_keys());
        }
        let matches_manifest = config_matches && added.is_empty() && changed.is_empty() && removed.is_empty();
        tx.commit()?;
        Ok(Freshness { snapshot, matches_manifest, config_matches, added, changed, removed,
            semantics: "comparison_to_supplied_complete_manifest_not_independent_source_attestation" })
    }
    pub fn find_snapshot(&mut self, name: &str, limit: u32) -> Result<FindResult> {
        if !(1..=1000).contains(&limit) { return Err(invalid("limit must be 1..1000")); }
        let tx = self.db.transaction()?;
        let snapshot = read_status(&tx)?;
        let mut nodes = {
            let mut stmt = tx.prepare("SELECT id,kind,name,evidence FROM nodes WHERE name=?1 ORDER BY id LIMIT ?2")?;
            let rows = stmt.query_map(params![name,limit+1], |r| Ok(Node {
                id:r.get(0)?,kind:r.get(1)?,name:r.get(2)?,evidence:r.get(3)?
            }))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let truncated = nodes.len() > limit as usize;
        nodes.truncate(limit as usize);
        tx.commit()?;
        Ok(FindResult { snapshot, nodes, truncated })
    }
    pub fn apply(&mut self, delta: &Delta) -> Result<i64> {
        if delta.schema != 1 { return Err(invalid("unsupported delta schema")); }
        let mut touched = HashSet::new();
        for id in delta.units.iter().map(|u| &u.id).chain(delta.deleted.iter()) {
            nonempty(id)?;
            if !touched.insert(id.as_str()) { return Err(invalid("duplicate touched unit")); }
        }
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_status(&tx)?;
        if current.config != delta.config || current.generation != delta.base_generation {
            return Err(invalid("stale generation or configuration"));
        }
        let mut replacements = Vec::new();
        for unit in &delta.units {
            nonempty(&unit.fingerprint)?;
            let existing: Option<String> = tx.query_row(
                "SELECT fingerprint FROM units WHERE id=?1", [&unit.id], |r| r.get(0)).optional()?;
            if existing.as_deref() == Some(unit.fingerprint.as_str()) {
                if !same_unit_facts(&tx,unit)? {
                    return Err(invalid(format!("fingerprint reused with different facts: {}",unit.id)));
                }
                touched.remove(unit.id.as_str());
            } else { replacements.push(unit); }
        }
        if touched.is_empty() { return Ok(current.generation); }
        // All outgoing facts belong to one compilation unit. Incoming facts
        // survive replacement and deferred foreign keys reject dangling IDs.
        for id in &delta.deleted {
            if tx.execute("DELETE FROM units WHERE id=?1", [id])? != 1 {
                return Err(invalid("cannot delete missing unit"));
            }
        }
        for unit in &replacements {
            tx.execute("DELETE FROM units WHERE id=?1", [&unit.id])?;
        }
        for unit in replacements {
            tx.execute("INSERT INTO units VALUES(?1,?2)", params![unit.id,unit.fingerprint])?;
            for dep in &unit.dependencies {
                nonempty(&dep.target)?; nonempty(&dep.fingerprint)?;
                tx.execute("INSERT INTO dependencies VALUES(?1,?2,?3)", params![unit.id,dep.target,dep.fingerprint])?;
            }
            for n in &unit.nodes {
                nonempty(&n.id)?; nonempty(&n.kind)?; nonempty(&n.evidence)?;
                tx.execute("INSERT INTO nodes VALUES(?1,?2,?3,?4,?5)", params![n.id,unit.id,n.kind,n.name,n.evidence])?;
            }
            for e in &unit.edges {
                nonempty(&e.kind)?; nonempty(&e.evidence)?;
                tx.execute("INSERT INTO edges VALUES(?1,?2,?3,?4,?5,?6)", params![unit.id,e.source,e.target,e.kind,e.certainty,e.evidence])?;
            }
        }
        // Every cross-unit edge requires a dependency on the owner of each
        // external endpoint. Check changed edge owners and incoming edges to
        // changed nodes (including node IDs that moved between units).
        for id in &touched {
            let missing: Option<String> = tx.query_row(
                "WITH incident AS (
                    SELECT owner,source,target FROM edges WHERE owner=?1
                    UNION SELECT e.owner,e.source,e.target FROM nodes n JOIN edges e ON e.source=n.id WHERE n.owner=?1
                    UNION SELECT e.owner,e.source,e.target FROM nodes n JOIN edges e ON e.target=n.id WHERE n.owner=?1
                 ), endpoints AS (
                    SELECT i.owner AS owner,n.owner AS target FROM incident i JOIN nodes n ON i.source=n.id
                    UNION SELECT i.owner,n.owner FROM incident i JOIN nodes n ON i.target=n.id
                 )
                 SELECT e.owner FROM endpoints e WHERE e.owner<>e.target
                 AND NOT EXISTS (SELECT 1 FROM dependencies d WHERE d.owner=e.owner AND d.target=e.target)
                 LIMIT 1",
                [*id], |r|r.get(0)).optional()?;
            if let Some(owner)=missing { return Err(invalid(format!("cross-unit edge lacks dependency: {owner}"))); }
        }
        // Check only dependency rows incident to changed units. The previous
        // committed generation already satisfied the global invariant.
        for id in touched {
            let stale: Option<String> = tx.query_row(
                "SELECT d.owner FROM dependencies d LEFT JOIN units u ON u.id=d.target
                 WHERE d.target=?1 AND (u.id IS NULL OR d.fingerprint<>u.fingerprint)
                 UNION ALL
                 SELECT d.owner FROM dependencies d LEFT JOIN units u ON u.id=d.target
                 WHERE d.owner=?1 AND (u.id IS NULL OR d.fingerprint<>u.fingerprint) LIMIT 1",
                [id], |r| r.get(0)).optional()?;
            if let Some(owner) = stale { return Err(invalid(format!("stale dependent unit: {owner}"))); }
        }
        let next = current.generation.checked_add(1).ok_or_else(|| invalid("generation overflow"))?;
        tx.execute("UPDATE meta SET generation=?1 WHERE singleton=1", [next])?;
        tx.commit()?;
        Ok(next)
    }
    /// Conservative reverse dependency closure; includes supplied roots
    /// (including newly added units). A truncated plan is not safe to apply.
    pub fn affected(&mut self, roots: &[String], limit: usize) -> Result<Affected> {
        if roots.is_empty() || !(1..=100000).contains(&limit) {
            return Err(invalid("invalid affected-unit budget"));
        }
        let tx = self.db.transaction()?;
        let snapshot = read_status(&tx)?;
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        let mut truncated = false;
        for root in roots {
            nonempty(root)?;
            if seen.contains(root) { continue; }
            if seen.len() == limit { truncated = true; break; }
            seen.insert(root.clone()); queue.push_back(root.clone());
        }
        {
            let mut stmt = tx.prepare("SELECT owner FROM dependencies WHERE target=?1 ORDER BY owner")?;
            'walk: while let Some(unit) = queue.pop_front() {
                let mut rows = stmt.query([unit])?;
                while let Some(row) = rows.next()? {
                    let owner: String = row.get(0)?;
                    if seen.contains(&owner) { continue; }
                    if seen.len() == limit { truncated = true; break 'walk; }
                    seen.insert(owner.clone()); queue.push_back(owner);
                }
            }
        }
        let mut units: Vec<_> = seen.into_iter().collect(); units.sort();
        tx.commit()?;
        Ok(Affected { snapshot, units, truncated })
    }
    pub fn find(&self, name: &str, limit: u32) -> Result<Vec<Node>> {
        if !(1..=1000).contains(&limit) { return Err(invalid("limit must be 1..1000")); }
        let mut stmt = self.db.prepare("SELECT id,kind,name,evidence FROM nodes WHERE name=?1 ORDER BY id LIMIT ?2")?;
        let rows = stmt.query_map(params![name,limit], |r| Ok(Node {
            id:r.get(0)?,kind:r.get(1)?,name:r.get(2)?,evidence:r.get(3)?
        }))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
    /// Bounded transitive relationship discovery. An empty kind matches all
    /// relationship kinds. Reverse walks retain original edge orientation.
    pub fn related(&mut self, root: &str, kind: &str, depth: usize, limit: usize, reverse: bool) -> Result<Related> {
        if !(1..=64).contains(&depth) || !(1..=10000).contains(&limit) {
            return Err(invalid("invalid relationship budget"));
        }
        let tx = self.db.transaction()?;
        let snapshot = read_status(&tx)?;
        let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE id=?1)", [root], |r|r.get(0))?;
        if !exists { return Err(invalid("unknown root")); }
        let endpoint = if reverse { "target" } else { "source" };
        let sql = if kind.is_empty() {
            format!("SELECT source,target,kind,certainty,evidence FROM edges WHERE {endpoint}=?1 AND ?2='' ORDER BY source,target,kind,owner,certainty,evidence LIMIT ?3")
        } else {
            format!("SELECT source,target,kind,certainty,evidence FROM edges WHERE {endpoint}=?1 AND kind=?2 ORDER BY source,target,kind,owner,certainty,evidence LIMIT ?3")
        };
        let mut seen = HashSet::from([root.to_owned()]);
        let mut queue = VecDeque::from([(root.to_owned(),0usize)]);
        let mut edges = Vec::new();
        let mut truncated = false;
        {
            let mut stmt = tx.prepare(&sql)?;
            'walk: while let Some((node,d)) = queue.pop_front() {
                if d >= depth { truncated = true; continue; }
                let mut rows = stmt.query(params![node,kind,(limit-edges.len()+1) as i64])?;
                while let Some(r) = rows.next()? {
                    if edges.len() == limit { truncated=true; break 'walk; }
                    let edge = Edge {source:r.get(0)?,target:r.get(1)?,kind:r.get(2)?,certainty:r.get(3)?,evidence:r.get(4)?};
                    let next = if reverse { &edge.source } else { &edge.target };
                    if seen.insert(next.clone()) { queue.push_back((next.clone(),d+1)); }
                    edges.push(edge);
                }
            }
        }
        tx.commit()?;
        Ok(Related { snapshot,edges,truncated })
    }
    pub fn paths(&mut self, from: &str, to: &str, kind: &str, max_depth: usize, budget: usize, reverse: bool) -> Result<Paths> {
        if !(1..=64).contains(&max_depth) || !(1..=100000).contains(&budget) {
            return Err(invalid("invalid path budget"));
        }
        let tx = self.db.transaction()?;
        let snapshot = read_status(&tx)?;
        for id in [from,to] {
            let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE id=?1)", [id], |r|r.get(0))?;
            if !exists { return Err(invalid("unknown endpoint")); }
        }
        let sql = if reverse {
            "SELECT source,target,kind,certainty,evidence FROM edges WHERE target=?1 AND kind=?2 ORDER BY source,owner,certainty,evidence LIMIT ?3"
        } else {
            "SELECT source,target,kind,certainty,evidence FROM edges WHERE source=?1 AND kind=?2 ORDER BY target,owner,certainty,evidence LIMIT ?3"
        };
        let mut queue = VecDeque::from([(from.to_owned(), Vec::<Edge>::new(), vec![from.to_owned()])]);
        let mut paths = Vec::new();
        let mut examined = 0;
        let mut truncated = false;
        {
            let mut stmt = tx.prepare(sql)?;
            while let Some((node, path, seen)) = queue.pop_front() {
                if node == to {
                    paths.push(path);
                    if paths.len() >= 100 { truncated |= !queue.is_empty(); break; }
                    continue;
                }
                if path.len() >= max_depth { truncated = true; continue; }
                if examined >= budget { truncated = true; break; }
                let remaining = budget - examined;
                let mut rows = stmt.query(params![node,kind,(remaining+1) as i64])?;
                while let Some(r) = rows.next()? {
                    if examined >= budget { truncated = true; break; }
                    examined += 1;
                    let edge = Edge { source:r.get(0)?, target:r.get(1)?, kind:r.get(2)?, certainty:r.get(3)?, evidence:r.get(4)? };
                    let next = if reverse { &edge.source } else { &edge.target };
                    if seen.contains(next) { continue; }
                    // Bound memory independently from edge exploration.
                    if queue.len() >= 4096 { truncated = true; continue; }
                    let mut visited = seen.clone(); visited.push(next.clone());
                    let mut route = path.clone(); let endpoint = next.clone(); route.push(edge);
                    queue.push_back((endpoint,route,visited));
                }
            }
        }
        tx.commit()?;
        Ok(Paths { snapshot, paths, truncated, examined_edges: examined, semantics:"structural_simple_paths_not_feasibility_proofs" })
    }
}
// Compare actual stored facts, not just the producer's opaque fingerprint.
// Sorting is order independent and preserves multiplicity (duplicate input
// facts cannot be accepted as a no-op).
fn same_unit_facts(db: &Connection, unit: &Unit) -> Result<bool> {
    fn rows(db: &Connection, sql: &str, id: &str) -> Result<Vec<Vec<String>>> {
        let mut stmt = db.prepare(sql)?;
        let columns = stmt.column_count();
        let rows = stmt.query_map([id], |row| (0..columns)
            .map(|i| row.get::<_,String>(i)).collect::<rusqlite::Result<Vec<_>>>())?;
        let mut result = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        result.sort();
        Ok(result)
    }
    let mut deps: Vec<_> = unit.dependencies.iter().map(|d| vec![d.target.clone(),d.fingerprint.clone()]).collect();
    let mut nodes: Vec<_> = unit.nodes.iter().map(|n| vec![n.id.clone(),n.kind.clone(),n.name.clone(),n.evidence.clone()]).collect();
    let mut edges: Vec<_> = unit.edges.iter().map(|e| vec![e.source.clone(),e.target.clone(),e.kind.clone(),e.certainty.clone(),e.evidence.clone()]).collect();
    deps.sort(); nodes.sort(); edges.sort();
    Ok(deps == rows(db,"SELECT target,fingerprint FROM dependencies WHERE owner=?1",&unit.id)?
        && nodes == rows(db,"SELECT id,kind,name,evidence FROM nodes WHERE owner=?1",&unit.id)?
        && edges == rows(db,"SELECT source,target,kind,certainty,evidence FROM edges WHERE owner=?1",&unit.id)?)
}

fn read_status(db: &Connection) -> Result<Status> {
    let s = db.query_row("SELECT schema_version,config,generation FROM meta WHERE singleton=1", [], |r| Ok(Status {
        schema:r.get(0)?,config:r.get(1)?,generation:r.get(2)?
    }))?;
    if s.schema != 1 { return Err(invalid("unsupported database schema")); }
    Ok(s)
}

pub mod mcp;

mod slice;
pub use slice::{Direction, GraphSlice};
pub mod coverage;

pub mod pilot_compare;
