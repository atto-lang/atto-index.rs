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
pub enum Boundary { Direct, Trap }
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
pub enum HandlerCandidate { Catch(SiteKey), Trap(SiteKey) }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathEnd { NoKnownCaller, TrapBoundary, RecursiveContext, DepthLimit, NonOrdinary }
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
#[derive(Clone, Debug)]
pub struct CallInventory {
    inventory: Inventory,
    graph_sha256: String,
    sites: BTreeMap<Decl, Vec<Site>>,
    outgoing: BTreeMap<Decl, Vec<CallLink>>,
    incoming: BTreeMap<Decl, Vec<CallLink>>,
}

fn number(s: &str, max: usize) -> Result<usize, String> {
    if s.is_empty() || s.len() > 4 || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0')) {
        return Err("noncanonical call integer".into());
    }
    let n = s.parse::<usize>().map_err(|_| "invalid call integer".to_string())?;
    if n > max { return Err("call integer budget".into()); }
    Ok(n)
}

impl CallInventory {
    pub fn decode(sites_wire: &[u8], calls_wire: &[u8], source: &[u8],
                  unit: &str, profile: Profile) -> Result<Self, String> {
        if calls_wire.len() > 512 * 1024 || !calls_wire.is_ascii() {
            return Err("call wire budget or encoding".into());
        }
        let inventory = Inventory::decode(sites_wire, source, unit, profile)?;
        let text = std::str::from_utf8(calls_wire).map_err(|_| "invalid call wire".to_string())?;
        let mut lines = text.strip_suffix('\n').ok_or("missing call newline")?.split('\n');
        let header: Vec<_> = lines.next().ok_or("missing call header")?.split('\t').collect();
        if header.as_slice() != [SCHEMA, inventory.snapshot(), "PARTIAL"] {
            return Err("call header mismatch".into());
        }
        let mut sites: BTreeMap<Decl, Vec<Site>> = BTreeMap::new();
        for site in inventory.sites() {
            sites.entry((site.key.module, site.key.declaration)).or_default().push(site);
        }
        let mut outgoing: BTreeMap<Decl, Vec<CallLink>> = BTreeMap::new();
        let mut incoming: BTreeMap<Decl, Vec<CallLink>> = BTreeMap::new();
        let mut prior = None;
        let mut count = 0;
        loop {
            let line = lines.next().ok_or("missing call footer")?;
            if line.len() > 128 { return Err("call line budget".into()); }
            let row: Vec<_> = line.split('\t').collect();
            match row.as_slice() {
                ["Z", n] => {
                    if number(n, MAX_LINKS)? != count || lines.next().is_some() {
                        return Err("incorrect call footer".into());
                    }
                    break;
                }
                ["C", m, d, n, tm, td, kind] => {
                    if count == MAX_LINKS { return Err("link budget".into()); }
                    let caller = (number(m, 4095)?, number(d, 4095)?);
                    let node = number(n, 4095)?;
                    let target = (number(tm, 4095)?, number(td, 4095)?);
                    let key = (caller, node);
                    if prior.is_some_and(|p| p >= key) { return Err("duplicate or unordered call".into()); }
                    prior = Some(key);
                    let from = sites.get(&caller).and_then(|v| v.get(node)).ok_or("unknown call site")?;
                    let to = sites.get(&target).and_then(|v| v.first()).ok_or("unknown call target")?;
                    let boundary = match (*kind, from.kind) {
                        ("DIRECT", Kind::CallGap) => Boundary::Direct,
                        ("TRAP", Kind::TrapGap) => Boundary::Trap,
                        _ => return Err("call boundary mismatch".into()),
                    };
                    let link = CallLink { caller: from.key.clone(), target: to.key.clone(), boundary };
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
        Ok(Self { inventory, graph_sha256, sites, outgoing, incoming })
    }
    pub fn lexical(&self) -> &Inventory { &self.inventory }
    pub fn graph_sha256(&self) -> &str { &self.graph_sha256 }
    fn root(&self, key: &SiteKey, expected_graph: &str) -> Result<Decl, String> {
        if expected_graph != self.graph_sha256 || key.snapshot != self.inventory.snapshot()
            || key.node != 0 || !self.sites.contains_key(&(key.module, key.declaration)) {
            return Err("stale graph or invalid declaration root".into());
        }
        Ok((key.module, key.declaration))
    }
    /// May-reach explicit origins in the declared local call graph. Includes
    /// trapped callee origins; does NOT classify which failures escape a trap.
    pub fn may_origins(&self, root: &SiteKey, expected_graph: &str) -> Result<PartialOrigins, String> {
        let root = self.root(root, expected_graph)?;
        let mut visited = BTreeSet::from([root]);
        let mut queue = VecDeque::from([root]);
        while let Some(d) = queue.pop_front() {
            if let Some(links) = self.outgoing.get(&d) {
                for link in links {
                    let target = (link.target.module, link.target.declaration);
                    if visited.insert(target) { queue.push_back(target); }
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
        Ok(PartialOrigins { graph_sha256: self.graph_sha256.clone(), origins, unknown_remainder: true })
    }
    /// Resolve an individual call occurrence, not the enclosing function's
    /// entire closure. An absent edge is unresolved, never evidence of no call.
    pub fn selected_call(&self, site: &SiteKey, expected_graph: &str) -> Result<PartialCalls, String> {
        if expected_graph != self.graph_sha256 || site.snapshot != self.inventory.snapshot() {
            return Err("stale graph or site snapshot".into());
        }
        let decl = (site.module, site.declaration);
        let entry = self.sites.get(&decl).and_then(|v| v.get(site.node)).ok_or("unknown call site")?;
        if !matches!(entry.kind, Kind::CallGap | Kind::TrapGap) {
            return Err("not a direct or trap call candidate".into());
        }
        let links = self.outgoing.get(&decl).and_then(|edges|
            edges.binary_search_by_key(&site.node, |edge| edge.caller.node).ok().map(|i| edges[i].clone()))
            .into_iter().collect();
        Ok(PartialCalls { graph_sha256: self.graph_sha256.clone(), links, unknown_remainder: true })
    }
    /// May-origins through this particular selected edge. This does not
    /// subtract trap-handled throws or predict a dynamic caller context.
    pub fn may_origins_at_call(&self, site: &SiteKey, expected_graph: &str) -> Result<PartialOrigins, String> {
        let selected = self.selected_call(site, expected_graph)?;
        match selected.links.first() {
            Some(link) => self.may_origins(&link.target, expected_graph),
            None => Ok(PartialOrigins { graph_sha256: self.graph_sha256.clone(),
                origins: Vec::new(), unknown_remainder: true }),
        }
    }
    /// Conditional ordinary-throw continuation through selected local callers.
    /// Every path assumes all earlier catches decline; a trap is a candidate
    /// boundary, not a proved active handler or a discharged Err. No runtime
    /// reachability, context authentication, cleanup, or recovery is inferred.
    pub fn candidate_handler_paths(&self, origin: &SiteKey, expected_graph: &str,
                                  max_depth: usize, max_paths: usize) -> Result<PartialHandlerPaths, String> {
        if expected_graph != self.graph_sha256 || origin.snapshot != self.inventory.snapshot()
            || !(1..=16).contains(&max_depth) || !(1..=128).contains(&max_paths) {
            return Err("stale graph/site or invalid path budget".into());
        }
        let decl = (origin.module, origin.declaration);
        let site = self.sites.get(&decl).and_then(|v| v.get(origin.node)).ok_or("unknown origin")?;
        let mut result = PartialHandlerPaths { graph_sha256: self.graph_sha256.clone(),
            paths: Vec::new(), truncated: false, unknown_remainder: true };
        if matches!(site.kind, Kind::Raise | Kind::Panic) {
            result.paths.push(CandidatePath { calls: Vec::new(), handlers: Vec::new(), end: PathEnd::NonOrdinary });
            return Ok(result);
        }
        if site.kind != Kind::Throw { return Err("not an explicit exceptional origin".into()); }

        struct Pending {
            decl: Decl,
            seen: Vec<Decl>,
            calls: Vec<CallLink>,
            handlers: Vec<HandlerCandidate>,
            terminal: Option<PathEnd>,
        }
        let initial = self.inventory.lexical_destinations(origin)?.candidates.into_iter()
            .map(HandlerCandidate::Catch).collect();
        let mut queue = VecDeque::from([Pending { decl, seen: vec![decl], calls: Vec::new(),
            handlers: initial, terminal: None }]);
        // Limit generated contexts as well as returned paths, so highly
        // branching graphs cannot allocate an exponential pending frontier.
        let mut generated = 1usize;
        const MAX_CONTEXTS: usize = 256;
        while let Some(state) = queue.pop_front() {
            if result.paths.len() >= max_paths {
                result.truncated = true;
                break;
            }
            let incoming = self.incoming.get(&state.decl).map(Vec::as_slice).unwrap_or(&[]);
            let end = state.terminal.or_else(|| {
                if incoming.is_empty() { Some(PathEnd::NoKnownCaller) }
                else if state.calls.len() >= max_depth { Some(PathEnd::DepthLimit) }
                else { None }
            });
            if let Some(end) = end {
                if end == PathEnd::DepthLimit { result.truncated = true; }
                result.paths.push(CandidatePath { calls: state.calls, handlers: state.handlers, end });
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
                    handlers.extend(self.inventory.call_catch_candidates(&link.caller)?
                        .into_iter().map(HandlerCandidate::Catch));
                    if seen.contains(&caller) { Some(PathEnd::RecursiveContext) }
                    else { seen.push(caller); None }
                };
                queue.push_back(Pending { decl: caller, seen, calls, handlers, terminal });
            }
        }
        Ok(result)
    }
    /// Reverse selected-declaration links only, not all dynamic callers.
    pub fn callers(&self, target: &SiteKey, expected_graph: &str) -> Result<PartialCalls, String> {
        let target = self.root(target, expected_graph)?;
        Ok(PartialCalls { graph_sha256: self.graph_sha256.clone(),
            links: self.incoming.get(&target).cloned().unwrap_or_default(), unknown_remainder: true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITES: &[u8] = include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv");
    const CALLS: &[u8] = include_bytes!("../tests/fixtures/error-calls-v1.tsv");
    fn decode(calls: &[u8]) -> Result<CallInventory, String> {
        CallInventory::decode(SITES, calls, b"fixture\n", "src/calls.atto", Profile::Compatibility)
    }
    #[test]
    fn java_fixture_cycles_and_trap_do_not_hide_origins() {
        let graph = decode(CALLS).unwrap();
        assert_eq!(graph.graph_sha256(), "ba43d82187962b9ba5a06fe553da3f96044bd2d2f0e9e6f9fd164d07f237be07");
        let sites = graph.lexical().sites();
        let r = graph.may_origins(&sites[0].key, graph.graph_sha256()).unwrap();
        assert_eq!(r.origins, vec![sites[4].key.clone(), sites[7].key.clone()]);
        assert!(r.unknown_remainder);
        assert_eq!(graph.may_origins(&sites[3].key, graph.graph_sha256()).unwrap(), r);
        let reverse = graph.callers(&sites[6].key, graph.graph_sha256()).unwrap();
        assert_eq!(reverse.links.len(), 1);
        assert_eq!(reverse.links[0].boundary, Boundary::Trap);
        assert_eq!(reverse.links[0].caller, sites[2].key);
        assert!(reverse.unknown_remainder);
        assert!(graph.may_origins(&sites[1].key, graph.graph_sha256()).is_err());
        assert!(graph.may_origins(&sites[0].key, "stale").is_err());
        let changed = std::str::from_utf8(CALLS).unwrap().replace("C\t0\t0\t2\t0\t2\tTRAP\n", "").replace("Z\t3", "Z\t2");
        let other = decode(changed.as_bytes()).unwrap();
        assert!(other.may_origins(&sites[0].key, graph.graph_sha256()).is_err());
        assert_eq!(other.may_origins(&sites[0].key, other.graph_sha256()).unwrap().origins, vec![sites[4].key.clone()]);
    }
    #[test]
    fn malformed_links_and_wrong_snapshot_fail_closed() {
        let text = std::str::from_utf8(CALLS).unwrap();
        for (from,to) in [
            ("PARTIAL","PROVEN"), ("391b1b2b","deadbeef"), ("DIRECT","TRAP"),
            ("C\t0\t0\t1","C\t0\t0\t0"), ("C\t0\t0\t1","C\t0\t0\t3"),
            ("C\t0\t0\t2","C\t0\t0\t1"), ("C\t0\t0\t1\t0\t1","C\t0\t0\t1\t0\t3"),
            ("C\t0\t1\t2","C\t0\t2\t2"), ("C\t0\t1\t2","C\t00\t1\t2"),
            ("Z\t3","Z\t2"), ("Z\t3\n",""),
        ] {
            assert!(decode(text.replace(from,to).as_bytes()).is_err(), "accepted {from} -> {to}");
        }
        assert!(decode(&CALLS[..CALLS.len()-1]).is_err());
        assert!(decode(format!("{text}\n").as_bytes()).is_err());
        assert!(CallInventory::decode(SITES, CALLS, b"wrong", "src/calls.atto", Profile::Compatibility).is_err());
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
        assert_eq!(graph.may_origins_at_call(&sites[1].key, hash).unwrap().origins,
                   vec![sites[4].key.clone(), sites[7].key.clone()]);
        let isolated = graph.may_origins_at_call(&sites[2].key, hash).unwrap();
        assert_eq!(isolated.origins, vec![sites[7].key.clone()]);
        assert!(isolated.unknown_remainder);
        assert!(graph.selected_call(&sites[8].key, hash).is_err()); // await is not synchronous
        assert!(graph.selected_call(&sites[4].key, hash).is_err()); // failure, not call
        assert!(graph.selected_call(&sites[1].key, "stale").is_err());
        let changed = std::str::from_utf8(CALLS).unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n", "").replace("Z\t3", "Z\t2");
        let other = decode(changed.as_bytes()).unwrap();
        assert!(other.selected_call(&sites[2].key, hash).is_err());
        let unresolved = other.selected_call(&sites[2].key, other.graph_sha256()).unwrap();
        assert!(unresolved.links.is_empty() && unresolved.unknown_remainder);
        let origins = other.may_origins_at_call(&sites[2].key, other.graph_sha256()).unwrap();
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
        let routes = graph.candidate_handler_paths(&sites[4].key, hash, 8, 16).unwrap();
        assert!(routes.unknown_remainder && !routes.truncated);
        assert_eq!(routes.paths.len(), 1);
        assert_eq!(routes.paths[0].end, PathEnd::RecursiveContext);
        assert_eq!(routes.paths[0].calls.iter().map(|c| c.caller.clone()).collect::<Vec<_>>(),
                   vec![sites[1].key.clone(), sites[5].key.clone()]);
        assert!(routes.paths[0].handlers.is_empty());
        let short = graph.candidate_handler_paths(&sites[4].key, hash, 1, 16).unwrap();
        assert!(short.truncated);
        assert_eq!(short.paths[0].end, PathEnd::DepthLimit);
        let panic = graph.candidate_handler_paths(&sites[7].key, hash, 8, 16).unwrap();
        assert_eq!(panic.paths[0].end, PathEnd::NonOrdinary);
        assert!(panic.paths[0].handlers.is_empty());
        assert!(graph.candidate_handler_paths(&sites[8].key, hash, 8, 16).is_err());
        assert!(graph.candidate_handler_paths(&sites[4].key, "stale", 8, 16).is_err());
        assert!(graph.candidate_handler_paths(&sites[4].key, hash, 0, 16).is_err());
        assert!(graph.candidate_handler_paths(&sites[4].key, hash, 8, 129).is_err());
    }

    #[test]
    fn distinct_caller_sites_do_not_merge_catch_and_trap_candidates() {
        let source = b"fixture\n";
        let wire = format!("atto-error-sites-v1\tp.atto\t{:x}\tCOMPATIBILITY\tPARTIAL\n\
F\t0\t0\t0\t61\nN\t-1\tROOT\nN\t0\tTRY\nN\t1\tPROTECTED\nN\t2\tCALL_GAP\nN\t1\tCATCH\nN\t4\tCALL_GAP\nN\t2\tTRAP_GAP\nE\n\
F\t0\t1\t0\t62\nN\t-1\tROOT\nN\t0\tTHROW\nE\nZ\t2\t9\n", Sha256::digest(source));
        let calls = format!("atto-error-calls-v1\t{:x}\tPARTIAL\n\
C\t0\t0\t3\t0\t1\tDIRECT\nC\t0\t0\t5\t0\t1\tDIRECT\nC\t0\t0\t6\t0\t1\tTRAP\nZ\t3\n", Sha256::digest(wire.as_bytes()));
        let graph = CallInventory::decode(wire.as_bytes(), calls.as_bytes(), source, "p.atto", Profile::Compatibility).unwrap();
        let sites = graph.lexical().sites();
        let routes = graph.candidate_handler_paths(&sites[8].key, graph.graph_sha256(), 8, 16).unwrap();
        assert_eq!(routes.paths.len(), 3);
        assert_eq!(routes.paths[0].handlers, vec![HandlerCandidate::Catch(sites[4].key.clone())]);
        assert!(routes.paths[1].handlers.is_empty()); // call in catch cannot select itself
        assert_eq!(routes.paths[2].handlers, vec![HandlerCandidate::Trap(sites[6].key.clone())]);
        assert_eq!(routes.paths[2].end, PathEnd::TrapBoundary);
        let limited = graph.candidate_handler_paths(&sites[8].key, graph.graph_sha256(), 8, 1).unwrap();
        assert!(limited.truncated && limited.unknown_remainder);
        assert_eq!(limited.paths.len(), 1);
    }

    #[test]
    fn wide_caller_frontier_is_bounded_and_explicitly_truncated() {
        let source = b"fixture\n";
        let mut wire = format!("atto-error-sites-v1\tp.atto\t{:x}\tCOMPATIBILITY\tPARTIAL\n\
F\t0\t0\t0\t61\nN\t-1\tROOT\n", Sha256::digest(source));
        for _ in 0..300 { wire.push_str("N\t0\tCALL_GAP\n"); }
        wire.push_str("E\nF\t0\t1\t0\t62\nN\t-1\tROOT\nN\t0\tTHROW\nE\nZ\t2\t303\n");
        let mut calls = format!("atto-error-calls-v1\t{:x}\tPARTIAL\n", Sha256::digest(wire.as_bytes()));
        for i in 1..=300 { calls.push_str(&format!("C\t0\t0\t{i}\t0\t1\tDIRECT\n")); }
        calls.push_str("Z\t300\n");
        let graph = CallInventory::decode(wire.as_bytes(), calls.as_bytes(), source, "p.atto", Profile::Compatibility).unwrap();
        let sites = graph.lexical().sites();
        let routes = graph.candidate_handler_paths(&sites[302].key, graph.graph_sha256(), 16, 128).unwrap();
        assert_eq!(routes.paths.len(), 128);
        assert!(routes.truncated && routes.unknown_remainder);
        assert!(routes.paths.iter().all(|p| p.calls.len() == 1 && p.end == PathEnd::NoKnownCaller));
        assert_eq!(routes.paths[0].calls[0].caller.node, 1);
        assert_eq!(routes.paths[127].calls[0].caller.node, 128);
    }

}
