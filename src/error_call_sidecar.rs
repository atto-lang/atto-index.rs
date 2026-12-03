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

}
