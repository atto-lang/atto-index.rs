//! Partial lexical inventory pilot, separate from facts-v1 and proof ingestion.
//! The caller supplies actual source bytes and expected unit/profile. Even a
//! matching digest and valid structure do not authenticate a compiler producer.
use sha2::{Digest, Sha256};

const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 64;
const MAX_WIRE: usize = 3 * 1024 * 1024;
pub const SCHEMA: &str = "atto-error-sites-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Strict,
    Compatibility,
}
impl Profile {
    fn label(self) -> &'static str {
        match self {
            Self::Strict => "STRICT",
            Self::Compatibility => "COMPATIBILITY",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Root,
    Block,
    Try,
    Protected,
    Catch,
    Finally,
    Branch,
    Throw,
    Raise,
    Panic,
    Gap,
    CallGap,
    TrapGap,
    RecoverGap,
    AwaitGap,
    TaskGap,
    DeferGap,
}
impl Kind {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "ROOT" => Self::Root,
            "BLOCK" => Self::Block,
            "TRY" => Self::Try,
            "PROTECTED" => Self::Protected,
            "CATCH" => Self::Catch,
            "FINALLY" => Self::Finally,
            "BRANCH" => Self::Branch,
            "THROW" => Self::Throw,
            "RAISE" => Self::Raise,
            "PANIC" => Self::Panic,
            "GAP" => Self::Gap,
            "CALL_GAP" => Self::CallGap,
            "TRAP_GAP" => Self::TrapGap,
            "RECOVER_GAP" => Self::RecoverGap,
            "AWAIT_GAP" => Self::AwaitGap,
            "TASK_GAP" => Self::TaskGap,
            "DEFER_GAP" => Self::DeferGap,
            _ => return Err("unknown site kind".into()),
        })
    }
    fn arm(self) -> bool {
        matches!(self, Self::Protected | Self::Catch | Self::Finally)
    }
    fn leaf(self) -> bool {
        matches!(
            self,
            Self::Throw
                | Self::Raise
                | Self::Panic
                | Self::Gap
                | Self::CallGap
                | Self::TrapGap
                | Self::RecoverGap
                | Self::AwaitGap
                | Self::TaskGap
                | Self::DeferGap
        )
    }
}

#[derive(Clone, Debug)]
struct Node {
    parent: Option<usize>,
    kind: Kind,
}
#[derive(Clone, Debug)]
struct Function {
    module: usize,
    declaration: usize,
    arity: usize,
    name: String,
    nodes: Vec<Node>,
    catches: Vec<Option<usize>>,
}

/// Identity is local to the digest of the complete sidecar, never a facts-v1
/// site key or an authenticated runtime occurrence. Names are display metadata.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SiteKey {
    pub snapshot: String,
    pub module: usize,
    pub declaration: usize,
    pub node: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub key: SiteKey,
    pub function_name: String,
    pub arity: usize,
    pub kind: Kind,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialRoutes {
    pub candidates: Vec<SiteKey>,
    pub unknown_remainder: bool,
}
#[derive(Clone, Debug)]
pub struct Inventory {
    unit: String,
    source_sha256: String,
    profile: Profile,
    snapshot: String,
    functions: Vec<Function>,
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_unit(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
        && s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}
fn number(s: &str, max: usize) -> Result<usize, String> {
    if s.is_empty()
        || s.len() > 5
        || !s.bytes().all(|c| c.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return Err("noncanonical integer".into());
    }
    let n = s
        .parse::<usize>()
        .map_err(|_| "invalid integer".to_string())?;
    if n > max {
        return Err("integer budget".into());
    }
    Ok(n)
}
fn decode_name(s: &str) -> Result<String, String> {
    if s.is_empty()
        || s.len() > 512
        || s.len() % 2 != 0
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("invalid name encoding".into());
    }
    let bytes: Vec<u8> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16))
        .collect::<Result<_, _>>()
        .map_err(|_| "invalid name hex".to_string())?;
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return Err("unsupported name".into());
    }
    String::from_utf8(bytes).map_err(|_| "invalid name bytes".into())
}
fn fields(line: &str) -> Result<Vec<&str>, String> {
    if line.len() > 1024 {
        return Err("line budget".into());
    }
    Ok(line.split('\t').collect())
}
fn validate(nodes: &[Node]) -> Result<Vec<Option<usize>>, String> {
    if nodes.is_empty() || nodes[0].kind != Kind::Root || nodes[0].parent.is_some() {
        return Err("invalid root".into());
    }
    let mut depths = vec![0; nodes.len()];
    let mut body = vec![false; nodes.len()];
    let mut catches = vec![None; nodes.len()];
    let mut finally = vec![false; nodes.len()];
    for (i, node) in nodes.iter().enumerate().skip(1) {
        let p = node.parent.ok_or("missing parent")?;
        if p >= i || node.kind == Kind::Root {
            return Err("invalid parent".into());
        }
        depths[i] = depths[p] + 1;
        if depths[i] > MAX_DEPTH {
            return Err("depth budget".into());
        }
        let parent = nodes[p].kind;
        if node.kind.arm() != (parent == Kind::Try) || parent.leaf() {
            return Err("invalid role".into());
        }
        match node.kind {
            Kind::Protected => {
                if body[p] {
                    return Err("duplicate protected arm".into());
                }
                body[p] = true;
            }
            Kind::Catch => {
                if catches[p].is_some() {
                    return Err("duplicate catch".into());
                }
                catches[p] = Some(i);
            }
            Kind::Finally => {
                if finally[p] {
                    return Err("duplicate finally".into());
                }
                finally[p] = true;
            }
            _ => {}
        }
    }
    for (i, node) in nodes.iter().enumerate() {
        if node.kind == Kind::Try && (!body[i] || (catches[i].is_none() && !finally[i])) {
            return Err("incomplete try".into());
        }
    }
    Ok(catches)
}

impl Inventory {
    pub fn decode(
        wire: &[u8],
        source: &[u8],
        unit: &str,
        profile: Profile,
    ) -> Result<Self, String> {
        if wire.len() > MAX_WIRE || source.len() > 1048576 || !wire.is_ascii() || !valid_unit(unit)
        {
            return Err("invalid input or budget".into());
        }
        let source_text =
            std::str::from_utf8(source).map_err(|_| "invalid source UTF-8".to_string())?;
        if source_text.encode_utf16().take(262145).count() > 262144 {
            return Err("source budget".into());
        }
        let source_hash = sha(source);
        let text = std::str::from_utf8(wire).map_err(|_| "invalid wire".to_string())?;
        let mut lines = text
            .strip_suffix('\n')
            .ok_or("missing final newline")?
            .split('\n');
        let header = fields(lines.next().ok_or("missing header")?)?;
        if header.as_slice()
            != [
                SCHEMA,
                unit,
                source_hash.as_str(),
                profile.label(),
                "PARTIAL",
            ]
        {
            return Err("header does not match expected source, unit, profile or schema".into());
        }
        let mut functions = Vec::new();
        let mut total = 0usize;
        let mut prior = None;
        loop {
            let record = fields(lines.next().ok_or("missing footer")?)?;
            match record.as_slice() {
                ["Z", count, node_count] => {
                    if number(count, MAX_NODES)? != functions.len()
                        || number(node_count, MAX_NODES)? != total
                        || lines.next().is_some()
                    {
                        return Err("incorrect footer or trailing records".into());
                    }
                    break;
                }
                ["F", m, d, a, name] => {
                    if functions.len() >= MAX_NODES {
                        return Err("function budget".into());
                    }
                    let module = number(m, 4095)?;
                    let declaration = number(d, 4095)?;
                    let arity = number(a, 4096)?;
                    let name = decode_name(name)?;
                    if prior.is_some_and(|p| p >= (module, declaration)) {
                        return Err("repeated or out-of-order function identity".into());
                    }
                    prior = Some((module, declaration));
                    let mut nodes = Vec::new();
                    loop {
                        let row = fields(lines.next().ok_or("unterminated function")?)?;
                        match row.as_slice() {
                            ["E"] => break,
                            ["N", p, k] => {
                                if total >= MAX_NODES {
                                    return Err("unit node budget".into());
                                }
                                let parent = if *p == "-1" {
                                    None
                                } else {
                                    Some(number(p, 4095)?)
                                };
                                nodes.push(Node {
                                    parent,
                                    kind: Kind::parse(k)?,
                                });
                                total += 1;
                            }
                            _ => return Err("unexpected function record".into()),
                        }
                    }
                    let catches = validate(&nodes)?;
                    functions.push(Function {
                        module,
                        declaration,
                        arity,
                        name,
                        nodes,
                        catches,
                    });
                }
                _ => return Err("unknown record".into()),
            }
        }
        Ok(Self {
            unit: unit.to_owned(),
            source_sha256: source_hash,
            profile,
            snapshot: sha(wire),
            functions,
        })
    }
    pub fn unit(&self) -> &str {
        &self.unit
    }
    pub fn source_sha256(&self) -> &str {
        &self.source_sha256
    }
    pub fn profile(&self) -> Profile {
        self.profile
    }
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }
    pub fn complete(&self) -> bool {
        false
    }
    pub fn proof_available(&self) -> bool {
        false
    }
    fn key(&self, f: &Function, node: usize) -> SiteKey {
        SiteKey {
            snapshot: self.snapshot.clone(),
            module: f.module,
            declaration: f.declaration,
            node,
        }
    }
    fn locate(&self, key: &SiteKey) -> Result<&Function, String> {
        if key.snapshot != self.snapshot {
            return Err("different sidecar snapshot".into());
        }
        let i = self
            .functions
            .binary_search_by_key(&(key.module, key.declaration), |f| {
                (f.module, f.declaration)
            })
            .map_err(|_| "unknown function".to_string())?;
        let f = &self.functions[i];
        if key.node >= f.nodes.len() {
            return Err("unknown site".into());
        }
        Ok(f)
    }
    pub fn sites(&self) -> Vec<Site> {
        let mut sites = Vec::new();
        for f in &self.functions {
            for (i, n) in f.nodes.iter().enumerate() {
                sites.push(Site {
                    key: self.key(f, i),
                    function_name: f.name.clone(),
                    arity: f.arity,
                    kind: n.kind,
                });
            }
        }
        sites
    }
    /// Candidate lexical catches only. Unknown remainder is unconditional;
    /// even an empty candidate list is not a proof of escape or absence.
    pub fn lexical_destinations(&self, key: &SiteKey) -> Result<PartialRoutes, String> {
        let f = self.locate(key)?;
        let n = &f.nodes[key.node];
        if !n.kind.leaf() {
            return Err("not a failure or unresolved site".into());
        }
        let mut candidates = Vec::new();
        if n.kind == Kind::Throw {
            let mut p = n.parent;
            while let Some(i) = p {
                let a = &f.nodes[i];
                if a.kind == Kind::Protected {
                    if let Some(c) = f.catches[a.parent.ok_or("invalid arm")?] {
                        candidates.push(self.key(f, c));
                    }
                }
                p = a.parent;
            }
        }
        Ok(PartialRoutes {
            candidates,
            unknown_remainder: true,
        })
    }
    /// Lexical ordinary-throw candidates conditional on a throw arriving at
    /// a selected direct call site. This is not evidence that it actually does.
    pub(crate) fn call_catch_candidates(&self, key: &SiteKey) -> Result<Vec<SiteKey>, String> {
        let f = self.locate(key)?;
        if f.nodes[key.node].kind != Kind::CallGap {
            return Err("not a direct call site".into());
        }
        let mut candidates = Vec::new();
        let mut p = f.nodes[key.node].parent;
        while let Some(i) = p {
            let a = &f.nodes[i];
            if a.kind == Kind::Protected {
                if let Some(c) = f.catches[a.parent.ok_or("invalid arm")?] {
                    candidates.push(self.key(f, c));
                }
            }
            p = a.parent;
        }
        Ok(candidates)
    }
    /// Reverse structural candidates; never all dynamic sources.
    pub fn lexical_sources(&self, catch: &SiteKey) -> Result<PartialRoutes, String> {
        let f = self.locate(catch)?;
        if f.nodes[catch.node].kind != Kind::Catch {
            return Err("not a catch site".into());
        }
        let mut candidates = Vec::new();
        for (i, n) in f.nodes.iter().enumerate() {
            if n.kind == Kind::Throw {
                let key = self.key(f, i);
                if self.lexical_destinations(&key)?.candidates.contains(catch) {
                    candidates.push(key);
                }
            }
        }
        Ok(PartialRoutes {
            candidates,
            unknown_remainder: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &[u8] = b"fixture\n";
    const UNIT: &str = "src/probe.atto";
    const WIRE: &[u8] = include_bytes!("../tests/fixtures/error-sites-v1.tsv");
    fn decode(wire: &[u8]) -> Result<Inventory, String> {
        Inventory::decode(wire, SOURCE, UNIT, Profile::Compatibility)
    }
    #[test]
    fn java_wire_and_snapshot_scoped_queries() {
        let inv = decode(WIRE).unwrap();
        assert_eq!(
            inv.snapshot(),
            "e9bab29df6d7220cd859d0e39818a0173e527718beac229f0af20cf3f367e063"
        );
        assert!(!inv.complete() && !inv.proof_available());
        let sites = inv.sites();
        assert_eq!(sites.len(), 12);
        assert_ne!(sites[3].key, sites[9].key); // same function name/arity, distinct declarations
        let r = inv.lexical_destinations(&sites[3].key).unwrap();
        assert_eq!(r.candidates, vec![sites[4].key.clone()]);
        assert!(r.unknown_remainder);
        assert!(inv
            .lexical_destinations(&sites[5].key)
            .unwrap()
            .candidates
            .is_empty());
        assert_eq!(
            inv.lexical_sources(&sites[4].key).unwrap().candidates,
            vec![sites[3].key.clone()]
        );
        let changed = std::str::from_utf8(WIRE)
            .unwrap()
            .replace("N\t2\tTHROW", "N\t2\tRAISE");
        let other = decode(changed.as_bytes()).unwrap();
        assert!(other.lexical_destinations(&sites[3].key).is_err());
        assert!(other
            .lexical_destinations(&other.sites()[3].key)
            .unwrap()
            .candidates
            .is_empty());
    }
    #[test]
    fn hostile_wire_and_stale_source_are_rejected() {
        let s = std::str::from_utf8(WIRE).unwrap();
        for (from, to) in [
            ("PARTIAL", "PROVEN"),
            ("COMPATIBILITY", "STRICT"),
            ("src/probe.atto", "../probe.atto"),
            ("F\t0\t1", "F\t0\t0"),
            ("F\t0\t1", "F\t00\t1"),
            ("70726f6265", "70726F6265"),
            ("70726f6265", "0a"),
            ("N\t-1\tROOT", "N\t0\tROOT"),
            ("N\t2\tTHROW", "N\t3\tTHROW"),
            ("N\t1\tPROTECTED", "N\t1\tBLOCK"),
            ("N\t1\tCATCH", "N\t1\tPROTECTED"),
            ("N\t4\tTHROW", "N\t4\tALIEN"),
            ("Z\t2\t12", "Z\t2\t11"),
            ("Z\t2\t12\n", ""),
            ("E\n", ""),
        ] {
            assert!(
                decode(s.replace(from, to).as_bytes()).is_err(),
                "accepted {from} -> {to}"
            );
        }
        assert!(decode(&WIRE[..WIRE.len() - 1]).is_err());
        assert!(decode(format!("{s}\n").as_bytes()).is_err());
        assert!(Inventory::decode(WIRE, b"fixture", UNIT, Profile::Compatibility).is_err());
        assert!(Inventory::decode(WIRE, SOURCE, UNIT, Profile::Strict).is_err());
        assert!(Inventory::decode(WIRE, SOURCE, "other.atto", Profile::Compatibility).is_err());
    }
    #[test]
    fn unresolved_boundaries_never_become_exact_routes() {
        let s = std::str::from_utf8(WIRE).unwrap();
        for kind in [
            "CALL_GAP",
            "TRAP_GAP",
            "RECOVER_GAP",
            "AWAIT_GAP",
            "TASK_GAP",
            "DEFER_GAP",
        ] {
            let changed = s.replace("N\t2\tTHROW", &format!("N\t2\t{kind}"));
            let inv = decode(changed.as_bytes()).unwrap();
            let route = inv.lexical_destinations(&inv.sites()[3].key).unwrap();
            assert!(route.candidates.is_empty() && route.unknown_remainder);
        }
    }
}
