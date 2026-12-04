//! Binds an escape scope to the existing compiler-declared dependency manifest.
//! Library reference only: the caller must obtain a current authenticated
//! inventory and exact fact generation. No producer completeness is inferred.
use crate::{dependencies::{self, Dimension, Manifest}, escape_reference::EscapeSnapshotIdentity, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, VecDeque};

const MAX_DECLARATIONS: usize = 65_536;
const MAX_DEPENDENCIES: usize = 262_144;
const MAX_KEY_BYTES: usize = 1024;

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn validate_inventory(manifest: &Manifest) -> Result<()> {
    if manifest.len() > MAX_DECLARATIONS {
        return Err("escape manifest declaration budget exceeded".into());
    }
    let mut count = 0usize;
    for (id, entry) in manifest {
        if id.len() > MAX_KEY_BYTES {
            return Err("escape manifest key budget exceeded".into());
        }
        count = count.checked_add(entry.dependencies.len())
            .ok_or("escape manifest dependency count overflow")?;
        if count > MAX_DEPENDENCIES {
            return Err("escape manifest dependency budget exceeded".into());
        }
        if entry.dependencies.iter().any(|d| d.target.len() > MAX_KEY_BYTES) {
            return Err("escape dependency key budget exceeded".into());
        }
    }
    dependencies::validate(manifest)
}

/// Conservative closure of every declared dependency dimension. Even a body
/// or analysis change behind an interface-only edge invalidates this scope.
/// This is deliberately more conservative than the dimension refresh planner.
pub fn scope_dependency_digest(manifest: &Manifest, owner: &str) -> Result<[u8; 32]> {
    validate_inventory(manifest)?;
    if !manifest.contains_key(owner) {
        return Err("escape scope owner absent from manifest".into());
    }
    let mut seen = BTreeSet::from([owner.to_owned()]);
    let mut queue = VecDeque::from([owner.to_owned()]);
    while let Some(id) = queue.pop_front() {
        for dep in &manifest[&id].dependencies {
            if seen.insert(dep.target.clone()) {
                queue.push_back(dep.target.clone());
            }
        }
    }
    let mut h = Sha256::new();
    h.update(b"atto-escape-dependency-scope-v1\0");
    field(&mut h, owner.as_bytes());
    h.update((seen.len() as u32).to_be_bytes());
    for id in seen {
        let entry = &manifest[&id];
        field(&mut h, id.as_bytes());
        field(&mut h, entry.fingerprints.interface.as_bytes());
        field(&mut h, entry.fingerprints.implementation.as_bytes());
        field(&mut h, entry.fingerprints.analysis.as_bytes());
        h.update((entry.dependencies.len() as u32).to_be_bytes());
        for dep in &entry.dependencies {
            field(&mut h, dep.target.as_bytes());
            h.update([match dep.dimension {
                Dimension::Interface => 1,
                Dimension::Implementation => 2,
                Dimension::Analysis => 3,
            }]);
            field(&mut h, dep.consumed.as_bytes());
        }
    }
    Ok(h.finalize().into())
}

/// Build graph-binding identity from current fact and compiler digests plus
/// dependency closure. The fact receipt is independent of the graph producer;
/// the generation is part of the scope so reuse across publication requires
/// explicit re-binding against the fresh inventory.
pub fn snapshot_identity(
    manifest: &Manifest,
    owner: &str,
    generation: i64,
    fact_receipt: [u8; 32],
    compiler_config: [u8; 32],
) -> Result<EscapeSnapshotIdentity> {
    if generation < 0 {
        return Err("invalid escape fact generation".into());
    }
    let closure = scope_dependency_digest(manifest, owner)?;
    let mut h = Sha256::new();
    h.update(b"atto-escape-analysis-scope-v1\0");
    h.update(generation.to_be_bytes());
    field(&mut h, owner.as_bytes());
    h.update(closure);
    Ok(EscapeSnapshotIdentity {
        source_manifest: fact_receipt,
        producer_identity: compiler_config,
        analysis_scope: h.finalize().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dependencies::{Dependency, Entry, Fingerprints};

    fn entry(name: &str) -> Entry {
        Entry {
            fingerprints: Fingerprints::new(name.as_bytes(), b"body", b"analysis"),
            dependencies: BTreeSet::new(),
        }
    }
    fn link(m: &mut Manifest, from: &str, to: &str) {
        let consumed = m[to].fingerprints.interface.clone();
        m.get_mut(from).unwrap().dependencies.insert(Dependency {
            target: to.into(), dimension: Dimension::Interface, consumed,
        });
    }
    #[test]
    fn dependency_cycles_and_unrelated_changes() {
        let mut m = Manifest::from([
            ("a".into(), entry("a")), ("b".into(), entry("b")),
            ("c".into(), entry("c")), ("isolated".into(), entry("isolated")),
        ]);
        link(&mut m, "a", "b");
        link(&mut m, "b", "c");
        link(&mut m, "c", "a");
        let original = scope_dependency_digest(&m, "a").unwrap();
        m.get_mut("isolated").unwrap().fingerprints.analysis = "1".repeat(64);
        assert_eq!(original, scope_dependency_digest(&m, "a").unwrap());
        m.get_mut("c").unwrap().fingerprints.implementation = "2".repeat(64);
        assert_ne!(original, scope_dependency_digest(&m, "a").unwrap());
        let changed = scope_dependency_digest(&m, "a").unwrap();
        m.get_mut("b").unwrap().dependencies.clear();
        assert_ne!(changed, scope_dependency_digest(&m, "a").unwrap());
        assert!(scope_dependency_digest(&m, "missing").is_err());
        m.remove("b");
        assert!(scope_dependency_digest(&m, "a").is_err());
    }

    #[test]
    fn binding_changes_with_generation_fact_receipt_and_configuration() {
        let m = Manifest::from([("a".into(), entry("a"))]);
        let identity = snapshot_identity(&m, "a", 1, [1; 32], [2; 32]).unwrap();
        for other in [
            snapshot_identity(&m, "a", 2, [1; 32], [2; 32]),
            snapshot_identity(&m, "a", 1, [3; 32], [2; 32]),
            snapshot_identity(&m, "a", 1, [1; 32], [3; 32]),
        ] {
            assert_ne!(identity, other.unwrap());
        }
        assert!(snapshot_identity(&m, "a", -1, [1; 32], [2; 32]).is_err());
    }
}
