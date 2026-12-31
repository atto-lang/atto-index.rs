//! Partial selected-declaration links, bound to the exact lexical inventory.
//! Structural call reachability is not runtime execution, escaping effects,
//! authenticated producer identity, or exceptional CFG equivalence.
use crate::error_site_sidecar::{Inventory, Kind, Profile, Site, SiteKey};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const SCHEMA: &str = "atto-error-calls-v1";
const MAX_LINKS: usize = 4096;
type Decl = (usize, usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    Direct,
    Trap,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallLink {
    pub caller: SiteKey,
    pub target: SiteKey, // declaration root
    pub boundary: Boundary,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialOrigins {
    pub graph_sha256: String,
    pub origins: Vec<SiteKey>,
    pub unknown_remainder: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialCalls {
    pub graph_sha256: String,
    pub links: Vec<CallLink>,
    pub unknown_remainder: bool,
}
/// Candidate only: lexical catch matching and dynamic activation are unverified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandlerCandidate {
    Catch(SiteKey),
    Trap(SiteKey),
}
/// No typed catch/payload metadata exists in this lexical wire version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NominalMatchEvidence {
    Unknown,
    NotApplicable,
}
impl HandlerCandidate {
    /// A lexical catch is not a verified nominal match. A trap has no
    /// nominal selector in this pilot; NotApplicable is not eligibility.
    pub fn nominal_match(&self) -> NominalMatchEvidence {
        match self {
            Self::Catch(_) => NominalMatchEvidence::Unknown,
            Self::Trap(_) => NominalMatchEvidence::NotApplicable,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathEnd {
    NoKnownCaller,
    TrapBoundary,
    RecursiveContext,
    DepthLimit,
    NonOrdinary,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidatePath {
    /// Inner-to-outer selected call occurrences, not runtime invocation IDs.
    pub calls: Vec<CallLink>,
    pub handlers: Vec<HandlerCandidate>,
    pub end: PathEnd,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialHandlerPaths {
    pub graph_sha256: String,
    pub paths: Vec<CandidatePath>,
    pub truncated: bool,
    pub unknown_remainder: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialWitness {
    pub graph_sha256: String,
    pub origin: SiteKey,
    pub links: Option<Vec<CallLink>>,
    pub witness_budget_exceeded: bool,
    pub unknown_remainder: bool,
}
#[derive(Clone, Debug)]
pub struct CallInventory {
    inventory: Inventory,
    graph_sha256: String,
    sites: BTreeMap<Decl, Vec<Site>>,
    outgoing: BTreeMap<Decl, Vec<CallLink>>,
    incoming: BTreeMap<Decl, Vec<CallLink>>,
}

fn number(s: &str, max: usize) -> Result<usize, String> {
    if s.is_empty()
        || s.len() > 4
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return Err("noncanonical call integer".into());
    }
    let n = s
        .parse::<usize>()
        .map_err(|_| "invalid call integer".to_string())?;
    if n > max {
        return Err("call integer budget".into());
    }
    Ok(n)
}

impl CallInventory {
    pub fn decode(
        sites_wire: &[u8],
        calls_wire: &[u8],
        source: &[u8],
        unit: &str,
        profile: Profile,
    ) -> Result<Self, String> {
        if calls_wire.len() > 512 * 1024 || !calls_wire.is_ascii() {
            return Err("call wire budget or encoding".into());
        }
        let inventory = Inventory::decode(sites_wire, source, unit, profile)?;
        let text = std::str::from_utf8(calls_wire).map_err(|_| "invalid call wire".to_string())?;
        let mut lines = text
            .strip_suffix('\n')
            .ok_or("missing call newline")?
            .split('\n');
        let header: Vec<_> = lines
            .next()
            .ok_or("missing call header")?
            .split('\t')
            .collect();
        if header.as_slice() != [SCHEMA, inventory.snapshot(), "PARTIAL"] {
            return Err("call header mismatch".into());
        }
        let mut sites: BTreeMap<Decl, Vec<Site>> = BTreeMap::new();
        for site in inventory.sites() {
            sites
                .entry((site.key.module, site.key.declaration))
                .or_default()
                .push(site);
        }
        let mut outgoing: BTreeMap<Decl, Vec<CallLink>> = BTreeMap::new();
        let mut incoming: BTreeMap<Decl, Vec<CallLink>> = BTreeMap::new();
        let mut prior = None;
        let mut count = 0;
        loop {
            let line = lines.next().ok_or("missing call footer")?;
            if line.len() > 128 {
                return Err("call line budget".into());
            }
            let row: Vec<_> = line.split('\t').collect();
            match row.as_slice() {
                ["Z", n] => {
                    if number(n, MAX_LINKS)? != count || lines.next().is_some() {
                        return Err("incorrect call footer".into());
                    }
                    break;
                }
                ["C", m, d, n, tm, td, kind] => {
                    if count == MAX_LINKS {
                        return Err("link budget".into());
                    }
                    let caller = (number(m, 4095)?, number(d, 4095)?);
                    let node = number(n, 4095)?;
                    let target = (number(tm, 4095)?, number(td, 4095)?);
                    let key = (caller, node);
                    if prior.is_some_and(|p| p >= key) {
                        return Err("duplicate or unordered call".into());
                    }
                    prior = Some(key);
                    let from = sites
                        .get(&caller)
                        .and_then(|v| v.get(node))
                        .ok_or("unknown call site")?;
                    let to = sites
                        .get(&target)
                        .and_then(|v| v.first())
                        .ok_or("unknown call target")?;
                    let boundary = match (*kind, from.kind) {
                        ("DIRECT", Kind::CallGap) => Boundary::Direct,
                        ("TRAP", Kind::TrapGap) => Boundary::Trap,
                        _ => return Err("call boundary mismatch".into()),
                    };
                    let link = CallLink {
                        caller: from.key.clone(),
                        target: to.key.clone(),
                        boundary,
                    };
                    outgoing.entry(caller).or_default().push(link.clone());
                    incoming.entry(target).or_default().push(link);
                    count += 1;
                }
                _ => return Err("unknown call record".into()),
            }
        }
        // Call wire header already binds exact lexical bytes. This is a
        // graph identity, not an authentication token or proof receipt.
        let graph_sha256 = format!("{:x}", Sha256::digest(calls_wire));
        Ok(Self {
            inventory,
            graph_sha256,
            sites,
            outgoing,
            incoming,
        })
    }
    pub fn lexical(&self) -> &Inventory {
        &self.inventory
    }
    pub fn graph_sha256(&self) -> &str {
        &self.graph_sha256
    }
    fn root(&self, key: &SiteKey, expected_graph: &str) -> Result<Decl, String> {
        if expected_graph != self.graph_sha256
            || key.snapshot != self.inventory.snapshot()
            || key.node != 0
            || !self.sites.contains_key(&(key.module, key.declaration))
        {
            return Err("stale graph or invalid declaration root".into());
        }
        Ok((key.module, key.declaration))
    }
    /// May-reach explicit origins in the declared local call graph. Includes
    /// trapped callee origins; does NOT classify which failures escape a trap.
    pub fn may_origins(
        &self,
        root: &SiteKey,
        expected_graph: &str,
    ) -> Result<PartialOrigins, String> {
        let root = self.root(root, expected_graph)?;
        let mut visited = BTreeSet::from([root]);
        let mut queue = VecDeque::from([root]);
        while let Some(d) = queue.pop_front() {
            if let Some(links) = self.outgoing.get(&d) {
                for link in links {
                    let target = (link.target.module, link.target.declaration);
                    if visited.insert(target) {
                        queue.push_back(target);
                    }
                }
            }
        }
        let mut origins = Vec::new();
        for d in visited {
            for site in &self.sites[&d] {
                if matches!(site.kind, Kind::Throw | Kind::Raise | Kind::Panic) {
                    origins.push(site.key.clone());
                }
            }
        }
        Ok(PartialOrigins {
            graph_sha256: self.graph_sha256.clone(),
            origins,
            unknown_remainder: true,
        })
    }
    /// Resolve an individual call occurrence, not the enclosing function's
    /// entire closure. An absent edge is unresolved, never evidence of no call.
    pub fn selected_call(
        &self,
        site: &SiteKey,
        expected_graph: &str,
    ) -> Result<PartialCalls, String> {
        if expected_graph != self.graph_sha256 || site.snapshot != self.inventory.snapshot() {
            return Err("stale graph or site snapshot".into());
        }
        let decl = (site.module, site.declaration);
        let entry = self
            .sites
            .get(&decl)
            .and_then(|v| v.get(site.node))
            .ok_or("unknown call site")?;
        if !matches!(entry.kind, Kind::CallGap | Kind::TrapGap) {
            return Err("not a direct or trap call candidate".into());
        }
        let links = self
            .outgoing
            .get(&decl)
            .and_then(|edges| {
                edges
                    .binary_search_by_key(&site.node, |edge| edge.caller.node)
                    .ok()
                    .map(|i| edges[i].clone())
            })
            .into_iter()
            .collect();
        Ok(PartialCalls {
            graph_sha256: self.graph_sha256.clone(),
            links,
            unknown_remainder: true,
        })
    }
    /// May-origins through this particular selected edge. This does not
    /// subtract trap-handled throws or predict a dynamic caller context.
    pub fn may_origins_at_call(
        &self,
        site: &SiteKey,
        expected_graph: &str,
    ) -> Result<PartialOrigins, String> {
        let selected = self.selected_call(site, expected_graph)?;
        match selected.links.first() {
            Some(link) => self.may_origins(&link.target, expected_graph),
            None => Ok(PartialOrigins {
                graph_sha256: self.graph_sha256.clone(),
                origins: Vec::new(),
                unknown_remainder: true,
            }),
        }
    }
    /// Conditional ordinary-throw continuation through selected local callers.
    /// Every path assumes all earlier catches decline; a trap is a candidate
    /// boundary, not a proved active handler or a discharged Err. No runtime
    /// reachability, context authentication, cleanup, or recovery is inferred.
    pub fn candidate_handler_paths(
        &self,
        origin: &SiteKey,
        expected_graph: &str,
        max_depth: usize,
        max_paths: usize,
    ) -> Result<PartialHandlerPaths, String> {
        if expected_graph != self.graph_sha256
            || origin.snapshot != self.inventory.snapshot()
            || !(1..=16).contains(&max_depth)
            || !(1..=128).contains(&max_paths)
        {
            return Err("stale graph/site or invalid path budget".into());
        }
        let decl = (origin.module, origin.declaration);
        let site = self
            .sites
            .get(&decl)
            .and_then(|v| v.get(origin.node))
            .ok_or("unknown origin")?;
        let mut result = PartialHandlerPaths {
            graph_sha256: self.graph_sha256.clone(),
            paths: Vec::new(),
            truncated: false,
            unknown_remainder: true,
        };
        if matches!(site.kind, Kind::Raise | Kind::Panic) {
            result.paths.push(CandidatePath {
                calls: Vec::new(),
                handlers: Vec::new(),
                end: PathEnd::NonOrdinary,
            });
            return Ok(result);
        }
        if site.kind != Kind::Throw {
            return Err("not an explicit exceptional origin".into());
        }

        struct Pending {
            decl: Decl,
            seen: Vec<Decl>,
            calls: Vec<CallLink>,
            handlers: Vec<HandlerCandidate>,
            terminal: Option<PathEnd>,
        }
        let initial = self
            .inventory
            .lexical_destinations(origin)?
            .candidates
            .into_iter()
            .map(HandlerCandidate::Catch)
            .collect();
        let mut queue = VecDeque::from([Pending {
            decl,
            seen: vec![decl],
            calls: Vec::new(),
            handlers: initial,
            terminal: None,
        }]);
        // Limit generated contexts as well as returned paths, so highly
        // branching graphs cannot allocate an exponential pending frontier.
        let mut generated = 1usize;
        const MAX_CONTEXTS: usize = 256;
        while let Some(state) = queue.pop_front() {
            if result.paths.len() >= max_paths {
                result.truncated = true;
                break;
            }
            let incoming = self
                .incoming
                .get(&state.decl)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let end = state.terminal.or(if incoming.is_empty() {
                Some(PathEnd::NoKnownCaller)
            } else if state.calls.len() >= max_depth {
                Some(PathEnd::DepthLimit)
            } else {
                None
            });
            if let Some(end) = end {
                if end == PathEnd::DepthLimit {
                    result.truncated = true;
                }
                result.paths.push(CandidatePath {
                    calls: state.calls,
                    handlers: state.handlers,
                    end,
                });
                continue;
            }
            for link in incoming {
                if generated >= MAX_CONTEXTS {
                    result.truncated = true;
                    break;
                }
                generated += 1;
                let caller = (link.caller.module, link.caller.declaration);
                let mut calls = state.calls.clone();
                calls.push(link.clone());
                let mut handlers = state.handlers.clone();
                let mut seen = state.seen.clone();
                let terminal = if link.boundary == Boundary::Trap {
                    handlers.push(HandlerCandidate::Trap(link.caller.clone()));
                    Some(PathEnd::TrapBoundary)
                } else {
                    handlers.extend(
                        self.inventory
                            .call_catch_candidates(&link.caller)?
                            .into_iter()
                            .map(HandlerCandidate::Catch),
                    );
                    if seen.contains(&caller) {
                        Some(PathEnd::RecursiveContext)
                    } else {
                        seen.push(caller);
                        None
                    }
                };
                queue.push_back(Pending {
                    decl: caller,
                    seen,
                    calls,
                    handlers,
                    terminal,
                });
            }
        }
        Ok(result)
    }
    /// A deterministic shortest structural witness starting with this exact
    /// call occurrence. No path (including a depth limit) proves nothing.
    /// The budget flag records whether a known path exceeded 64 hops.
    pub fn witness_at_call(
        &self,
        call: &SiteKey,
        origin: &SiteKey,
        expected_graph: &str,
    ) -> Result<PartialWitness, String> {
        let destination = self.explicit_origin_decl(origin, expected_graph)?;
        let selected = self.selected_call(call, expected_graph)?;
        let mut result = PartialWitness {
            graph_sha256: self.graph_sha256.clone(),
            origin: origin.clone(),
            links: None,
            witness_budget_exceeded: false,
            unknown_remainder: true,
        };
        let Some(first) = selected.links.first() else {
            return Ok(result);
        };
        let start = (first.target.module, first.target.declaration);
        let mut visited = BTreeSet::from([start]);
        let mut queue = VecDeque::from([start]);
        let mut predecessor: BTreeMap<Decl, CallLink> = BTreeMap::new();
        while let Some(d) = queue.pop_front() {
            if d == destination {
                break;
            }
            if let Some(edges) = self.outgoing.get(&d) {
                for edge in edges {
                    let target = (edge.target.module, edge.target.declaration);
                    if visited.insert(target) {
                        predecessor.insert(target, edge.clone());
                        queue.push_back(target);
                    }
                }
            }
        }
        if !visited.contains(&destination) {
            return Ok(result);
        }
        let mut tail = Vec::new();
        let mut cursor = destination;
        while cursor != start {
            if tail.len() == 63 {
                result.witness_budget_exceeded = true;
                return Ok(result);
            }
            let edge = predecessor.get(&cursor).ok_or("missing path predecessor")?;
            tail.push(edge.clone());
            cursor = (edge.caller.module, edge.caller.declaration);
        }
        tail.reverse();
        let mut links = vec![first.clone()];
        links.extend(tail);
        result.links = Some(links);
        Ok(result)
    }

    fn explicit_origin_decl(&self, origin: &SiteKey, expected_graph: &str) -> Result<Decl, String> {
        if expected_graph != self.graph_sha256 || origin.snapshot != self.inventory.snapshot() {
            return Err("stale graph or origin snapshot".into());
        }
        let decl = (origin.module, origin.declaration);
        let site = self
            .sites
            .get(&decl)
            .and_then(|v| v.get(origin.node))
            .ok_or("unknown origin site")?;
        if !matches!(site.kind, Kind::Throw | Kind::Raise | Kind::Panic) {
            return Err("not an explicit exceptional origin".into());
        }
        Ok(decl)
    }

    /// Every declared call occurrence whose target may structurally reach
    /// this origin. Not exhaustive dynamic callers or escaping effects.
    pub fn may_calls_for_origin(
        &self,
        origin: &SiteKey,
        expected_graph: &str,
    ) -> Result<PartialCalls, String> {
        let start = self.explicit_origin_decl(origin, expected_graph)?;
        let mut visited = BTreeSet::from([start]);
        let mut queue = VecDeque::from([start]);
        let mut links = Vec::new();
        while let Some(d) = queue.pop_front() {
            if let Some(edges) = self.incoming.get(&d) {
                for edge in edges {
                    links.push(edge.clone());
                    let caller = (edge.caller.module, edge.caller.declaration);
                    if visited.insert(caller) {
                        queue.push_back(caller);
                    }
                }
            }
        }
        links.sort_by_key(|e| (e.caller.module, e.caller.declaration, e.caller.node));
        Ok(PartialCalls {
            graph_sha256: self.graph_sha256.clone(),
            links,
            unknown_remainder: true,
        })
    }

    /// Conditional reverse ordinary-throw origins for an exact catch site.
    /// Start with lexical throws and direct calls in its protected context,
    /// then follow only DIRECT links. Every candidate assumes intervening
    /// catches decline. No nominal match, runtime reachability or recovery
    /// is proved. A trap stops ordinary-throw propagation; unresolved
    /// sites, recovery, task joins and external callers remain unknown.
    pub fn may_origins_for_catch(&self, catch: &SiteKey, expected_graph: &str)
        -> Result<PartialOrigins, String> {
        if expected_graph != self.graph_sha256 {
            return Err("stale error graph".into());
        }
        // Also validates the exact snapshot, declaration, node and kind.
        let lexical = self.inventory.lexical_sources(catch)?;
        let mut origins: BTreeMap<(usize, usize, usize), SiteKey> = BTreeMap::new();
        for key in lexical.candidates {
            origins.insert((key.module, key.declaration, key.node), key);
        }
        let decl = (catch.module, catch.declaration);
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        if let Some(edges) = self.outgoing.get(&decl) {
            for edge in edges {
                if edge.boundary == Boundary::Direct
                    && self.inventory.call_catch_candidates(&edge.caller)?.contains(catch) {
                    let target = (edge.target.module, edge.target.declaration);
                    if visited.insert(target) { queue.push_back(target); }
                }
            }
        }
        while let Some(d) = queue.pop_front() {
            for site in &self.sites[&d] {
                if site.kind == Kind::Throw {
                    let key = &site.key;
                    origins.insert((key.module, key.declaration, key.node), key.clone());
                }
            }
            if let Some(edges) = self.outgoing.get(&d) {
                for edge in edges {
                    if edge.boundary == Boundary::Direct {
                        let target = (edge.target.module, edge.target.declaration);
                        if visited.insert(target) { queue.push_back(target); }
                    }
                }
            }
        }
        Ok(PartialOrigins { graph_sha256: self.graph_sha256.clone(),
            origins: origins.into_values().collect(), unknown_remainder: true })
    }

    /// Shortest conditional ordinary-throw witness from the exact protected
    /// catch context to an origin. Empty links mean a local lexical candidate;
    /// None means no known witness, never proof of absence. Edges are ordered
    /// outer-to-inner and never cross a trap or invent a task-join relation.
    pub fn witness_for_catch(&self, catch: &SiteKey, origin: &SiteKey, expected_graph: &str)
        -> Result<PartialWitness, String> {
        let destination = self.explicit_origin_decl(origin, expected_graph)?;
        let lexical = self.inventory.lexical_sources(catch)?;
        let entry = &self.sites[&destination][origin.node];
        if entry.kind != Kind::Throw { return Err("not an ordinary throw origin".into()); }
        let mut result = PartialWitness { graph_sha256: self.graph_sha256.clone(),
            origin: origin.clone(), links: None, witness_budget_exceeded: false, unknown_remainder: true };
        if lexical.candidates.contains(origin) {
            result.links = Some(Vec::new());
            return Ok(result);
        }
        let decl = (catch.module, catch.declaration);
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        // predecessor records None for the first edge's parent, including
        // recursive entry back into the declaration containing the catch.
        let mut predecessor: BTreeMap<Decl, (Option<Decl>, CallLink)> = BTreeMap::new();
        if let Some(edges) = self.outgoing.get(&decl) {
            for edge in edges {
                if edge.boundary != Boundary::Direct
                    || !self.inventory.call_catch_candidates(&edge.caller)?.contains(catch) {
                    continue;
                }
                let target = (edge.target.module, edge.target.declaration);
                if visited.insert(target) {
                    predecessor.insert(target, (None, edge.clone()));
                    queue.push_back(target);
                }
            }
        }
        while let Some(d) = queue.pop_front() {
            if d == destination { break; }
            if let Some(edges) = self.outgoing.get(&d) {
                for edge in edges {
                    if edge.boundary != Boundary::Direct { continue; }
                    let target = (edge.target.module, edge.target.declaration);
                    if visited.insert(target) {
                        predecessor.insert(target, (Some(d), edge.clone()));
                        queue.push_back(target);
                    }
                }
            }
        }
        if !visited.contains(&destination) { return Ok(result); }
        let mut cursor = destination;
        let mut links = Vec::new();
        loop {
            if links.len() == 64 {
                result.witness_budget_exceeded = true;
                return Ok(result);
            }
            let (parent, edge) = predecessor.get(&cursor).ok_or("missing catch witness predecessor")?;
            links.push(edge.clone());
            match parent { Some(p) => cursor = *p, None => break }
        }
        links.reverse();
        result.links = Some(links);
        Ok(result)
    }

    /// Reverse selected-declaration links only, not all dynamic callers.
    pub fn callers(&self, target: &SiteKey, expected_graph: &str) -> Result<PartialCalls, String> {
        let target = self.root(target, expected_graph)?;
        Ok(PartialCalls {
            graph_sha256: self.graph_sha256.clone(),
            links: self.incoming.get(&target).cloned().unwrap_or_default(),
            unknown_remainder: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITES: &[u8] = include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv");
    const CALLS: &[u8] = include_bytes!("../tests/fixtures/error-calls-v1.tsv");
    fn decode(calls: &[u8]) -> Result<CallInventory, String> {
        CallInventory::decode(
            SITES,
            calls,
            b"fixture\n",
            "src/calls.atto",
            Profile::Compatibility,
        )
    }
    #[test]
    fn java_fixture_cycles_and_trap_do_not_hide_origins() {
        let graph = decode(CALLS).unwrap();
        assert_eq!(
            graph.graph_sha256(),
            "ba43d82187962b9ba5a06fe553da3f96044bd2d2f0e9e6f9fd164d07f237be07"
        );
        let sites = graph.lexical().sites();
        let r = graph
            .may_origins(&sites[0].key, graph.graph_sha256())
            .unwrap();
        assert_eq!(r.origins, vec![sites[4].key.clone(), sites[7].key.clone()]);
        assert!(r.unknown_remainder);
        assert_eq!(
            graph
                .may_origins(&sites[3].key, graph.graph_sha256())
                .unwrap(),
            r
        );
        let reverse = graph.callers(&sites[6].key, graph.graph_sha256()).unwrap();
        assert_eq!(reverse.links.len(), 1);
        assert_eq!(reverse.links[0].boundary, Boundary::Trap);
        assert_eq!(reverse.links[0].caller, sites[2].key);
        assert!(reverse.unknown_remainder);
        assert!(graph
            .may_origins(&sites[1].key, graph.graph_sha256())
            .is_err());
        assert!(graph.may_origins(&sites[0].key, "stale").is_err());
        let changed = std::str::from_utf8(CALLS)
            .unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n", "")
            .replace("Z\t3", "Z\t2");
        let other = decode(changed.as_bytes()).unwrap();
        assert!(other
            .may_origins(&sites[0].key, graph.graph_sha256())
            .is_err());
        assert_eq!(
            other
                .may_origins(&sites[0].key, other.graph_sha256())
                .unwrap()
                .origins,
            vec![sites[4].key.clone()]
        );
    }
    #[test]
    fn malformed_links_and_wrong_snapshot_fail_closed() {
        let text = std::str::from_utf8(CALLS).unwrap();
        for (from, to) in [
            ("PARTIAL", "PROVEN"),
            ("391b1b2b", "deadbeef"),
            ("DIRECT", "TRAP"),
            ("C\t0\t0\t1", "C\t0\t0\t0"),
            ("C\t0\t0\t1", "C\t0\t0\t3"),
            ("C\t0\t0\t2", "C\t0\t0\t1"),
            ("C\t0\t0\t1\t0\t1", "C\t0\t0\t1\t0\t3"),
            ("C\t0\t1\t2", "C\t0\t2\t2"),
            ("C\t0\t1\t2", "C\t00\t1\t2"),
            ("Z\t3", "Z\t2"),
            ("Z\t3\n", ""),
        ] {
            assert!(
                decode(text.replace(from, to).as_bytes()).is_err(),
                "accepted {from} -> {to}"
            );
        }
        assert!(decode(&CALLS[..CALLS.len() - 1]).is_err());
        assert!(decode(format!("{text}\n").as_bytes()).is_err());
        assert!(CallInventory::decode(
            SITES,
            CALLS,
            b"wrong",
            "src/calls.atto",
            Profile::Compatibility
        )
        .is_err());
    }
    #[test]
    fn individual_calls_keep_distinct_contexts_and_unresolved_remainders() {
        let graph = decode(CALLS).unwrap();
        let sites = graph.lexical().sites();
        let hash = graph.graph_sha256();
        let direct = graph.selected_call(&sites[1].key, hash).unwrap();
        let trap = graph.selected_call(&sites[2].key, hash).unwrap();
        assert_eq!(direct.links[0].target, sites[3].key);
        assert_eq!(trap.links[0].target, sites[6].key);
        assert_eq!(direct.links[0].boundary, Boundary::Direct);
        assert_eq!(trap.links[0].boundary, Boundary::Trap);
        assert_eq!(
            graph
                .may_origins_at_call(&sites[1].key, hash)
                .unwrap()
                .origins,
            vec![sites[4].key.clone(), sites[7].key.clone()]
        );
        let isolated = graph.may_origins_at_call(&sites[2].key, hash).unwrap();
        assert_eq!(isolated.origins, vec![sites[7].key.clone()]);
        assert!(isolated.unknown_remainder);
        assert!(graph.selected_call(&sites[8].key, hash).is_err()); // await is not synchronous
        assert!(graph.selected_call(&sites[4].key, hash).is_err()); // failure, not call
        assert!(graph.selected_call(&sites[1].key, "stale").is_err());
        let changed = std::str::from_utf8(CALLS)
            .unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n", "")
            .replace("Z\t3", "Z\t2");
        let other = decode(changed.as_bytes()).unwrap();
        assert!(other.selected_call(&sites[2].key, hash).is_err());
        let unresolved = other
            .selected_call(&sites[2].key, other.graph_sha256())
            .unwrap();
        assert!(unresolved.links.is_empty() && unresolved.unknown_remainder);
        let origins = other
            .may_origins_at_call(&sites[2].key, other.graph_sha256())
            .unwrap();
        assert!(origins.origins.is_empty() && origins.unknown_remainder);
        let mut foreign = sites[2].key.clone();
        foreign.snapshot = "foreign".to_owned();
        assert!(graph.selected_call(&foreign, hash).is_err());
    }

    #[test]
    fn bounded_caller_paths_preserve_trap_and_recursive_context() {
        let graph = decode(CALLS).unwrap();
        let sites = graph.lexical().sites();
        let hash = graph.graph_sha256();
        let routes = graph
            .candidate_handler_paths(&sites[4].key, hash, 8, 16)
            .unwrap();
        assert!(routes.unknown_remainder && !routes.truncated);
        assert_eq!(routes.paths.len(), 1);
        assert_eq!(routes.paths[0].end, PathEnd::RecursiveContext);
        assert_eq!(
            routes.paths[0]
                .calls
                .iter()
                .map(|c| c.caller.clone())
                .collect::<Vec<_>>(),
            vec![sites[1].key.clone(), sites[5].key.clone()]
        );
        assert!(routes.paths[0].handlers.is_empty());
        let short = graph
            .candidate_handler_paths(&sites[4].key, hash, 1, 16)
            .unwrap();
        assert!(short.truncated);
        assert_eq!(short.paths[0].end, PathEnd::DepthLimit);
        let panic = graph
            .candidate_handler_paths(&sites[7].key, hash, 8, 16)
            .unwrap();
        assert_eq!(panic.paths[0].end, PathEnd::NonOrdinary);
        assert!(panic.paths[0].handlers.is_empty());
        assert!(graph
            .candidate_handler_paths(&sites[8].key, hash, 8, 16)
            .is_err());
        assert!(graph
            .candidate_handler_paths(&sites[4].key, "stale", 8, 16)
            .is_err());
        assert!(graph
            .candidate_handler_paths(&sites[4].key, hash, 0, 16)
            .is_err());
        assert!(graph
            .candidate_handler_paths(&sites[4].key, hash, 8, 129)
            .is_err());
    }

    #[test]
    fn distinct_caller_sites_do_not_merge_catch_and_trap_candidates() {
        let source = b"fixture\n";
        let wire = format!("atto-error-sites-v1\tp.atto\t{:x}\tCOMPATIBILITY\tPARTIAL\n\
F\t0\t0\t0\t61\nN\t-1\tROOT\nN\t0\tTRY\nN\t1\tPROTECTED\nN\t2\tCALL_GAP\nN\t1\tCATCH\nN\t4\tCALL_GAP\nN\t2\tTRAP_GAP\nE\n\
F\t0\t1\t0\t62\nN\t-1\tROOT\nN\t0\tTHROW\nE\nZ\t2\t9\n", Sha256::digest(source));
        let calls = format!(
            "atto-error-calls-v1\t{:x}\tPARTIAL\n\
C\t0\t0\t3\t0\t1\tDIRECT\nC\t0\t0\t5\t0\t1\tDIRECT\nC\t0\t0\t6\t0\t1\tTRAP\nZ\t3\n",
            Sha256::digest(wire.as_bytes())
        );
        let graph = CallInventory::decode(
            wire.as_bytes(),
            calls.as_bytes(),
            source,
            "p.atto",
            Profile::Compatibility,
        )
        .unwrap();
        let sites = graph.lexical().sites();
        let routes = graph
            .candidate_handler_paths(&sites[8].key, graph.graph_sha256(), 8, 16)
            .unwrap();
        assert_eq!(routes.paths.len(), 3);
        assert_eq!(
            routes.paths[0].handlers,
            vec![HandlerCandidate::Catch(sites[4].key.clone())]
        );
        assert!(routes.paths[1].handlers.is_empty()); // call in catch cannot select itself
        assert_eq!(
            routes.paths[2].handlers,
            vec![HandlerCandidate::Trap(sites[6].key.clone())]
        );
        assert_eq!(routes.paths[2].end, PathEnd::TrapBoundary);
        assert_eq!(
            routes.paths[0].handlers[0].nominal_match(),
            NominalMatchEvidence::Unknown
        );
        assert_eq!(
            routes.paths[2].handlers[0].nominal_match(),
            NominalMatchEvidence::NotApplicable
        );
        let limited = graph
            .candidate_handler_paths(&sites[8].key, graph.graph_sha256(), 8, 1)
            .unwrap();
        assert!(limited.truncated && limited.unknown_remainder);
        assert_eq!(limited.paths.len(), 1);
    }

    #[test]
    fn wide_caller_frontier_is_bounded_and_explicitly_truncated() {
        let source = b"fixture\n";
        let mut wire = format!(
            "atto-error-sites-v1\tp.atto\t{:x}\tCOMPATIBILITY\tPARTIAL\n\
F\t0\t0\t0\t61\nN\t-1\tROOT\n",
            Sha256::digest(source)
        );
        for _ in 0..300 {
            wire.push_str("N\t0\tCALL_GAP\n");
        }
        wire.push_str("E\nF\t0\t1\t0\t62\nN\t-1\tROOT\nN\t0\tTHROW\nE\nZ\t2\t303\n");
        let mut calls = format!(
            "atto-error-calls-v1\t{:x}\tPARTIAL\n",
            Sha256::digest(wire.as_bytes())
        );
        for i in 1..=300 {
            calls.push_str(&format!("C\t0\t0\t{i}\t0\t1\tDIRECT\n"));
        }
        calls.push_str("Z\t300\n");
        let graph = CallInventory::decode(
            wire.as_bytes(),
            calls.as_bytes(),
            source,
            "p.atto",
            Profile::Compatibility,
        )
        .unwrap();
        let sites = graph.lexical().sites();
        let routes = graph
            .candidate_handler_paths(&sites[302].key, graph.graph_sha256(), 16, 128)
            .unwrap();
        assert_eq!(routes.paths.len(), 128);
        assert!(routes.truncated && routes.unknown_remainder);
        assert!(routes
            .paths
            .iter()
            .all(|p| p.calls.len() == 1 && p.end == PathEnd::NoKnownCaller));
        assert_eq!(routes.paths[0].calls[0].caller.node, 1);
        assert_eq!(routes.paths[127].calls[0].caller.node, 128);
    }

    #[test]
    fn witness_preserves_first_call_and_reverse_occurrences() {
        let g = decode(CALLS).unwrap();
        let s = g.lexical().sites();
        let h = g.graph_sha256();
        let path = g.witness_at_call(&s[1].key, &s[7].key, h).unwrap();
        assert!(path.unknown_remainder && !path.witness_budget_exceeded);
        assert_eq!(path.origin, s[7].key);
        assert_eq!(path.graph_sha256, h);
        let links = path.links.unwrap();
        assert_eq!(
            links.iter().map(|e| e.caller.clone()).collect::<Vec<_>>(),
            vec![s[1].key.clone(), s[5].key.clone(), s[2].key.clone()]
        );
        assert_eq!(links.last().unwrap().boundary, Boundary::Trap);
        let direct = g
            .witness_at_call(&s[2].key, &s[7].key, h)
            .unwrap()
            .links
            .unwrap();
        assert_eq!(direct.len(), 1);
        let absent = g.witness_at_call(&s[2].key, &s[4].key, h).unwrap();
        assert!(absent.links.is_none() && absent.unknown_remainder);
        let reverse = g.may_calls_for_origin(&s[7].key, h).unwrap();
        assert_eq!(
            reverse
                .links
                .iter()
                .map(|e| e.caller.clone())
                .collect::<Vec<_>>(),
            vec![s[1].key.clone(), s[2].key.clone(), s[5].key.clone()]
        );
        assert!(reverse.unknown_remainder);
        assert!(g.witness_at_call(&s[1].key, &s[7].key, "stale").is_err());
        assert!(g.witness_at_call(&s[1].key, &s[8].key, h).is_err());
        assert!(g.may_calls_for_origin(&s[0].key, h).is_err());
    }

    #[test]
    fn catch_sources_follow_only_direct_edges_and_deduplicate_cycles() {
        let source = b"fixture\n";
        let mut wire = format!("atto-error-sites-v1\tp.atto\t{:x}\tSTRICT\tPARTIAL\n", Sha256::digest(source));
        let functions = [
            "N\t-1\tROOT\nN\t0\tTRY\nN\t1\tPROTECTED\nN\t2\tTHROW\nN\t2\tCALL_GAP\nN\t2\tTRAP_GAP\nN\t1\tCATCH\nN\t6\tCALL_GAP\nN\t6\tTHROW\n",
            "N\t-1\tROOT\nN\t0\tTHROW\nN\t0\tRAISE\nN\t0\tPANIC\nN\t0\tCALL_GAP\nN\t0\tTRAP_GAP\n",
            "N\t-1\tROOT\nN\t0\tTHROW\nN\t0\tCALL_GAP\n",
            "N\t-1\tROOT\nN\t0\tTHROW\n",
            "N\t-1\tROOT\nN\t0\tTHROW\n",
        ];
        for (d, nodes) in functions.iter().enumerate() {
            wire.push_str(&format!("F\t0\t{d}\t0\t66\n{nodes}E\n"));
        }
        wire.push_str("Z\t5\t22\n");
        let calls = format!("atto-error-calls-v1\t{:x}\tPARTIAL\nC\t0\t0\t4\t0\t1\tDIRECT\nC\t0\t0\t5\t0\t3\tTRAP\nC\t0\t0\t7\t0\t4\tDIRECT\nC\t0\t1\t4\t0\t2\tDIRECT\nC\t0\t1\t5\t0\t3\tTRAP\nC\t0\t2\t2\t0\t1\tDIRECT\nZ\t6\n", Sha256::digest(wire.as_bytes()));
        let g = CallInventory::decode(wire.as_bytes(), calls.as_bytes(), source, "p.atto", Profile::Strict).unwrap();
        let sites = g.lexical().sites();
        let h = g.graph_sha256();
        let r = g.may_origins_for_catch(&sites[6].key, h).unwrap();
        assert_eq!(r.origins, vec![sites[3].key.clone(), sites[10].key.clone(), sites[16].key.clone()]);
        assert!(r.unknown_remainder);
        let local = g.witness_for_catch(&sites[6].key, &sites[3].key, h).unwrap();
        assert_eq!(local.links, Some(Vec::new()));
        let remote = g.witness_for_catch(&sites[6].key, &sites[16].key, h).unwrap();
        assert!(remote.unknown_remainder && !remote.witness_budget_exceeded);
        let links = remote.links.unwrap();
        assert_eq!(links.iter().map(|l| l.caller.clone()).collect::<Vec<_>>(),
            vec![sites[4].key.clone(), sites[13].key.clone()]);
        assert!(links.iter().all(|l| l.boundary == Boundary::Direct));
        for i in [8, 19, 21] { // same catch body, trapped callee, unrelated callee
            let w = g.witness_for_catch(&sites[6].key, &sites[i].key, h).unwrap();
            assert!(w.links.is_none() && w.unknown_remainder);
        }
        assert!(g.witness_for_catch(&sites[6].key, &sites[11].key, h).is_err()); // raise
        assert!(g.witness_for_catch(&sites[6].key, &sites[12].key, h).is_err()); // panic
        assert!(g.witness_for_catch(&sites[6].key, &sites[16].key, "stale").is_err());
        assert!(g.may_origins_for_catch(&sites[6].key, "stale").is_err());
        assert!(g.may_origins_for_catch(&sites[3].key, h).is_err());
        let mut foreign = sites[6].key.clone();
        foreign.snapshot = "foreign".into();
        assert!(g.may_origins_for_catch(&foreign, h).is_err());
        // Removing the only protected direct entry eliminates remote candidates.
        let changed = calls.replace("C\t0\t0\t4\t0\t1\tDIRECT\n", "").replace("Z\t6", "Z\t5");
        let other = CallInventory::decode(wire.as_bytes(), changed.as_bytes(), source, "p.atto", Profile::Strict).unwrap();
        assert!(other.may_origins_for_catch(&sites[6].key, h).is_err());
        assert_eq!(other.may_origins_for_catch(&sites[6].key, other.graph_sha256()).unwrap().origins,
            vec![sites[3].key.clone()]);
    }

    #[test]
    fn long_witness_is_unknown_not_unreachable() {
        let source = b"chain";
        let source_hash = format!("{:x}", Sha256::digest(source));
        let mut sites =
            format!("atto-error-sites-v1\tchain.atto\t{source_hash}\tSTRICT\tPARTIAL\n");
        for d in 0..66 {
            sites.push_str(&format!(
                "F\t0\t{d}\t0\t66\nN\t-1\tROOT\nN\t0\t{}\nE\n",
                if d == 65 { "THROW" } else { "CALL_GAP" }
            ));
        }
        sites.push_str("Z\t66\t132\n");
        let mut calls = format!(
            "{SCHEMA}\t{:x}\tPARTIAL\n",
            Sha256::digest(sites.as_bytes())
        );
        for d in 0..65 {
            calls.push_str(&format!("C\t0\t{d}\t1\t0\t{}\tDIRECT\n", d + 1));
        }
        calls.push_str("Z\t65\n");
        let g = CallInventory::decode(
            sites.as_bytes(),
            calls.as_bytes(),
            source,
            "chain.atto",
            Profile::Strict,
        )
        .unwrap();
        let all = g.lexical().sites();
        let h = g.graph_sha256();
        let over = g.witness_at_call(&all[1].key, &all[131].key, h).unwrap();
        assert!(over.links.is_none() && over.witness_budget_exceeded && over.unknown_remainder);
        let at_limit = g.witness_at_call(&all[3].key, &all[131].key, h).unwrap();
        assert!(!at_limit.witness_budget_exceeded);
        assert_eq!(at_limit.links.unwrap().len(), 64);
        assert_eq!(
            g.may_calls_for_origin(&all[131].key, h)
                .unwrap()
                .links
                .len(),
            65
        );
    }
}
