//! Test-only exact integer-set reference for future snapshot-local bitmap queries.
//! Not a production Roaring implementation, serialization format, or cache.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SparseWords(BTreeMap<u64, u64>);

impl SparseWords {
    fn insert(&mut self, id: u64) {
        *self.0.entry(id / 64).or_default() |= 1u64 << (id % 64);
    }

    fn remove(&mut self, id: u64) {
        let key = id / 64;
        if let Some(word) = self.0.get_mut(&key) {
            *word &= !(1u64 << (id % 64));
            if *word == 0 {
                self.0.remove(&key);
            }
        }
    }

    fn intersection(&self, rhs: &Self) -> Self {
        let mut out = Self::default();
        for (&key, &word) in &self.0 {
            let both = word & rhs.0.get(&key).copied().unwrap_or(0);
            if both != 0 {
                out.0.insert(key, both);
            }
        }
        out
    }

    fn union(&self, rhs: &Self) -> Self {
        let mut out = self.clone();
        for (&key, &word) in &rhs.0 {
            *out.0.entry(key).or_default() |= word;
        }
        out
    }

    fn difference(&self, rhs: &Self) -> Self {
        let mut out = Self::default();
        for (&key, &word) in &self.0 {
            let remaining = word & !rhs.0.get(&key).copied().unwrap_or(0);
            if remaining != 0 {
                out.0.insert(key, remaining);
            }
        }
        out
    }

    fn members(&self) -> BTreeSet<u64> {
        let mut out = BTreeSet::new();
        for (&key, &word) in &self.0 {
            let mut remaining = word;
            while remaining != 0 {
                let bit = u64::from(remaining.trailing_zeros());
                out.insert(key * 64 + bit);
                remaining &= remaining - 1;
            }
        }
        out
    }

    fn canonical(&self) -> bool {
        self.0
            .iter()
            .all(|(&key, &word)| key <= u64::MAX / 64 && word != 0)
    }
}

const IDS: [u64; 8] = [0, 1, 63, 64, 65, 1 << 32, u64::MAX - 1, u64::MAX];

fn from_mask(mask: u16) -> (SparseWords, BTreeSet<u64>) {
    let mut bitmap = SparseWords::default();
    let mut oracle = BTreeSet::new();
    for (bit, id) in IDS.into_iter().enumerate() {
        if mask & (1u16 << bit) != 0 {
            bitmap.insert(id);
            bitmap.insert(id); // duplicate insertion must be idempotent
            oracle.insert(id);
        }
    }
    (bitmap, oracle)
}

#[test]
fn exhaustive_pairwise_set_algebra() {
    let sets: Vec<_> = (0..256).map(from_mask).collect();
    for (left, a) in &sets {
        assert!(left.canonical());
        assert_eq!(&left.members(), a);
        for (right, b) in &sets {
            let intersection = left.intersection(right);
            let union = left.union(right);
            let difference = left.difference(right);
            assert!(intersection.canonical());
            assert!(union.canonical());
            assert!(difference.canonical());
            assert_eq!(intersection.members(), a.intersection(b).copied().collect());
            assert_eq!(union.members(), a.union(b).copied().collect());
            assert_eq!(difference.members(), a.difference(b).copied().collect());
            assert_eq!(union.difference(&difference), right.clone());
        }
    }
}

#[test]
fn exhaustive_insert_remove_transitions() {
    for mask in 0..256 {
        let (initial, oracle) = from_mask(mask);
        for id in IDS {
            let mut bitmap = initial.clone();
            let mut expected = oracle.clone();
            bitmap.insert(id);
            expected.insert(id);
            assert_eq!(bitmap.members(), expected);
            bitmap.remove(id);
            bitmap.remove(id);
            expected.remove(&id);
            assert!(bitmap.canonical());
            assert_eq!(bitmap.members(), expected);
        }
    }
}

#[test]
fn sparse_high_ids_never_require_dense_address_space() {
    let (mut bitmap, _) = from_mask(255);
    assert_eq!(bitmap.0.len(), 4);
    for id in IDS {
        bitmap.remove(id);
    }
    assert!(bitmap.0.is_empty());
}

#[test]
fn negative_controls_detect_boundary_alias_and_missing_deletion() {
    let (expected, oracle) = from_mask(255);
    let mut aliased = SparseWords::default();
    for id in IDS {
        aliased.insert(u64::from(id as u32));
    }
    assert_ne!(aliased.members(), oracle);
    let mut should_remove = oracle;
    should_remove.remove(&u64::MAX);
    assert_ne!(expected.members(), should_remove);
}

// These tags model already-admitted immutable snapshot identities. They do
// not authenticate a database or compute an ID-mapping digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SnapshotTag {
    store: [u8; 16],
    generation: u64,
    mapping: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SnapshotSet {
    tag: SnapshotTag,
    words: SparseWords,
}

#[derive(Clone, Copy, Debug)]
enum SetOp {
    Intersection,
    Union,
    Difference,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SnapshotMismatch;

impl SnapshotSet {
    fn combine(&self, rhs: &Self, op: SetOp) -> Result<Self, SnapshotMismatch> {
        if self.tag != rhs.tag {
            return Err(SnapshotMismatch);
        }
        let words = match op {
            SetOp::Intersection => self.words.intersection(&rhs.words),
            SetOp::Union => self.words.union(&rhs.words),
            SetOp::Difference => self.words.difference(&rhs.words),
        };
        Ok(Self {
            tag: self.tag,
            words,
        })
    }
}

fn snapshot_tag(mask: u8) -> SnapshotTag {
    SnapshotTag {
        store: [mask & 1; 16],
        generation: if mask & 2 == 0 { 0 } else { u64::MAX },
        mapping: [(mask >> 2) & 1; 32],
    }
}

#[test]
fn exhaustive_snapshot_set_admission() {
    let mut admitted = 0;
    let mut rejected = 0;
    for ltag in 0..8 {
        for rtag in 0..8 {
            for lmask in 0..16 {
                for rmask in 0..16 {
                    // Full 8-ID arithmetic is tested separately; choose 16 representative
                    // set patterns for the admission cross-product.
                    let (lwords, a) = from_mask(lmask * 17);
                    let (rwords, b) = from_mask(rmask * 17);
                    let left = SnapshotSet {
                        tag: snapshot_tag(ltag),
                        words: lwords,
                    };
                    let right = SnapshotSet {
                        tag: snapshot_tag(rtag),
                        words: rwords,
                    };
                    let before = (left.clone(), right.clone());
                    for op in [SetOp::Intersection, SetOp::Union, SetOp::Difference] {
                        let result = left.combine(&right, op);
                        if ltag == rtag {
                            let expected: BTreeSet<u64> = match op {
                                SetOp::Intersection => a.intersection(&b).copied().collect(),
                                SetOp::Union => a.union(&b).copied().collect(),
                                SetOp::Difference => a.difference(&b).copied().collect(),
                            };
                            let actual = result.unwrap();
                            assert_eq!(actual.tag, left.tag);
                            assert!(actual.words.canonical());
                            assert_eq!(actual.words.members(), expected);
                            admitted += 1;
                        } else {
                            assert_eq!(result, Err(SnapshotMismatch));
                            rejected += 1;
                        }
                        assert_eq!((&left, &right), (&before.0, &before.1));
                    }
                }
            }
        }
    }
    assert_eq!(admitted, 6_144);
    assert_eq!(rejected, 43_008);
}

#[test]
fn identical_bits_do_not_imply_identical_declarations() {
    let (words, _) = from_mask(1);
    let left = SnapshotSet {
        tag: snapshot_tag(0),
        words,
    };
    for changed_dimension in [1, 2, 4] {
        let right = SnapshotSet {
            tag: snapshot_tag(changed_dimension),
            words: left.words.clone(),
        };
        assert_eq!(left.words, right.words);
        assert_eq!(
            left.combine(&right, SetOp::Intersection),
            Err(SnapshotMismatch)
        );
    }
}

