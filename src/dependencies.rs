//! Host-only reference contract for compiler-declared dependency manifests.
//! Not wired to linked-package compilation or the SQLite refresh planner yet.
use crate::Result;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Dimension {
    Interface,
    Implementation,
    Analysis,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fingerprints {
    pub interface: String,
    pub implementation: String,
    pub analysis: String,
}
impl Fingerprints {
    /// Inputs must be canonical compiler-issued material, not source-text guesses.
    /// Analysis material must include relevant compiler/config/target identity.
    pub fn new(interface: &[u8], implementation: &[u8], analysis: &[u8]) -> Self {
        fn hash(domain: &[u8], value: &[u8]) -> String {
            let mut h = Sha256::new();
            h.update(b"atto-index-fingerprint-v1\0");
            h.update(domain);
            h.update([0u8]);
            h.update((value.len() as u64).to_be_bytes());
            h.update(value);
            format!("{:x}", h.finalize())
        }
        Self {
            interface: hash(b"interface", interface),
            implementation: hash(b"implementation", implementation),
            analysis: hash(b"analysis", analysis),
        }
    }
    fn get(&self, d: Dimension) -> &str {
        match d {
            Dimension::Interface => &self.interface,
            Dimension::Implementation => &self.implementation,
            Dimension::Analysis => &self.analysis,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Dependency {
    pub target: String,
    pub dimension: Dimension,
    pub consumed: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub fingerprints: Fingerprints,
    pub dependencies: BTreeSet<Dependency>,
}
pub type Manifest = BTreeMap<String, Entry>;
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn validate(manifest: &Manifest) -> Result<()> {
    for (id, entry) in manifest {
        if id.is_empty()
            || id.contains('\0')
            || !hex(&entry.fingerprints.interface)
            || !hex(&entry.fingerprints.implementation)
            || !hex(&entry.fingerprints.analysis)
        {
            return Err("invalid manifest identity or fingerprint".into());
        }
        let mut seen = BTreeSet::new();
        for d in &entry.dependencies {
            if !seen.insert((&d.target, d.dimension)) {
                return Err("duplicate dependency dimension".into());
            }
            let target = manifest
                .get(&d.target)
                .ok_or_else(|| format!("missing dependency {} for {id}", d.target))?;
            if d.consumed != target.fingerprints.get(d.dimension) {
                return Err(format!("stale dependency {} for {id}", d.target));
            }
        }
    }
    Ok(())
}
/// All old/new reverse-reachable owners of a changed/removed/new declaration.
/// Conservative even for interface-only dependencies: not a minimal dirty set.
pub fn affected(old: &Manifest, new: &Manifest) -> BTreeSet<String> {
    let mut reverse: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for m in [old, new] {
        for (id, e) in m {
            for d in &e.dependencies {
                reverse.entry(&d.target).or_default().insert(id);
            }
        }
    }
    let mut dirty: BTreeSet<String> = old
        .keys()
        .chain(new.keys())
        .filter(|k| old.get(*k) != new.get(*k))
        .cloned()
        .collect();
    let mut queue: VecDeque<String> = dirty.iter().cloned().collect();
    while let Some(id) = queue.pop_front() {
        if let Some(owners) = reverse.get(id.as_str()) {
            for &owner in owners {
                if dirty.insert(owner.to_owned()) {
                    queue.push_back(owner.to_owned());
                }
            }
        }
    }
    dirty
}
/// Conditional transition check. Every dirty surviving owner must be reanalyzed
/// even if normalized emitted facts ultimately remain identical.
pub fn verify_transition(
    old: &Manifest,
    new: &Manifest,
    reanalyzed: &BTreeSet<String>,
) -> Result<BTreeSet<String>> {
    validate(old)?;
    validate(new)?;
    let dirty = affected(old, new);
    if let Some(id) = dirty
        .iter()
        .find(|id| new.contains_key(*id) && !reanalyzed.contains(*id))
    {
        return Err(format!("dirty declaration not reanalyzed: {id}"));
    }
    Ok(dirty)
}
/// One incremental planning round over previously validated compiler facts.
/// A replacement supplies all three freshly computed summary fingerprints;
/// None denotes deletion. Callers must supply all edited/new/deleted roots,
/// including synthetic lookup units whose results changed.
///
/// Only consumers of a changed dimension are scheduled. Recompute those
/// consumers and repeat if their summaries change; do not assume transitive
/// summaries stay unchanged. This is not a whole-program completeness proof.
pub fn round_frontier(
    old: &Manifest,
    replacements: &BTreeMap<String, Option<Fingerprints>>,
) -> Result<BTreeSet<String>> {
    validate(old)?;
    for (id, fingerprints) in replacements {
        if id.is_empty() || id.contains('\0') {
            return Err("invalid replacement identity".into());
        }
        if let Some(f) = fingerprints {
            if !hex(&f.interface) || !hex(&f.implementation) || !hex(&f.analysis) {
                return Err("invalid replacement fingerprint".into());
            }
        } else if !old.contains_key(id) {
            return Err(format!("cannot delete unknown declaration: {id}"));
        }
    }
    let mut pending = BTreeSet::new();
    for (owner, entry) in old {
        if replacements.contains_key(owner) {
            // This owner was already reanalyzed or is being removed.
            continue;
        }
        for dependency in &entry.dependencies {
            if let Some(replacement) = replacements.get(&dependency.target) {
                let changed = match replacement {
                    Some(f) => f.get(dependency.dimension) != dependency.consumed,
                    None => true,
                };
                if changed {
                    pending.insert(owner.clone());
                    break;
                }
            }
        }
    }
    Ok(pending)
}

/// Audit a completed dimension-aware refresh against both manifests.
/// Unchanged consumers may be reused only when their previously recorded
/// dependency fingerprints still match the final manifest. A changed entry
/// (including a changed dependency set) needs an actual analysis receipt.
/// This validates the declared contract, not the truth/completeness of the
/// producer's summaries or whether an asserted reanalysis really ran.
pub fn verify_dimension_transition(
    old: &Manifest,
    new: &Manifest,
    reanalyzed: &BTreeSet<String>,
) -> Result<BTreeSet<String>> {
    validate(old)?;
    validate(new)?;
    let changed: BTreeSet<String> = old
        .keys()
        .chain(new.keys())
        .filter(|id| old.get(*id) != new.get(*id))
        .cloned()
        .collect();
    if let Some(id) = changed
        .iter()
        .find(|id| new.contains_key(*id) && !reanalyzed.contains(*id))
    {
        return Err(format!("changed declaration not reanalyzed: {id}"));
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(n: &str) -> Entry {
        Entry {
            fingerprints: Fingerprints::new(n.as_bytes(), b"body", b"compiler"),
            dependencies: BTreeSet::new(),
        }
    }
    fn link(m: &mut Manifest, owner: &str, target: &str) {
        let consumed = m[target].fingerprints.interface.clone();
        m.get_mut(owner).unwrap().dependencies.insert(Dependency {
            target: target.into(),
            dimension: Dimension::Interface,
            consumed,
        });
    }
    #[test]
    fn transitive_invalidation_and_cycles() {
        let mut old = Manifest::from([
            ("a".into(), entry("a")),
            ("b".into(), entry("b")),
            ("c".into(), entry("c")),
            ("isolated".into(), entry("d")),
        ]);
        link(&mut old, "a", "b");
        link(&mut old, "b", "c");
        link(&mut old, "c", "a");
        let mut new = old.clone();
        new.get_mut("c").unwrap().fingerprints.implementation =
            Fingerprints::new(b"c", b"new body", b"compiler").implementation;
        assert!(verify_transition(&old, &new, &BTreeSet::from(["c".into()])).is_err());
        let expected = BTreeSet::from(["a".into(), "b".into(), "c".into()]);
        assert_eq!(verify_transition(&old, &new, &expected).unwrap(), expected);
        new.remove("b");
        assert!(validate(&new).is_err());
    }
    #[test]
    fn independent_fingerprint_domains_and_stale_input() {
        let f = Fingerprints::new(b"x", b"x", b"x");
        assert_ne!(f.interface, f.implementation);
        assert_ne!(f.implementation, f.analysis);
        let mut m = Manifest::from([("a".into(), entry("a")), ("b".into(), entry("b"))]);
        link(&mut m, "a", "b");
        m.get_mut("b").unwrap().fingerprints.interface =
            Fingerprints::new(b"new", b"body", b"compiler").interface;
        assert!(validate(&m).is_err());
    }
}
