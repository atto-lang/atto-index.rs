//! Independent reference checkers. No automatic PROVEN result is emitted by
//! index queries until checked-IR exporters bind these inputs to exact snapshots.
use crate::Result;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Site {
    pub block: String,
    pub ordinal: u32,
}
pub type Cfg = BTreeMap<String, BTreeSet<String>>;
fn reachable(cfg: &Cfg, entry: &str, excluded: Option<&str>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut q = VecDeque::from([entry.to_owned()]);
    while let Some(b) = q.pop_front() {
        if excluded == Some(b.as_str()) || !found.insert(b.clone()) {
            continue;
        }
        if let Some(succ) = cfg.get(&b) {
            q.extend(succ.iter().cloned());
        }
    }
    found
}
/// Verify ordinary non-phi def-use dominance by an independent reachability
/// witness: deleting a dominating block makes the use block unreachable.
/// Ordinals refer to the same checked block instruction sequence.
pub fn verify_def_use(cfg: &Cfg, entry: &str, def: &Site, use_site: &Site) -> Result<()> {
    if !cfg.contains_key(entry) || cfg.values().flatten().any(|s| !cfg.contains_key(s)) {
        return Err("invalid CFG".into());
    }
    let live = reachable(cfg, entry, None);
    if !live.contains(&def.block) || !live.contains(&use_site.block) {
        return Err("unreachable or unknown definition/use".into());
    }
    if def.block == use_site.block {
        if def.ordinal >= use_site.ordinal {
            return Err("definition does not precede use".into());
        }
    } else if reachable(cfg, entry, Some(&def.block)).contains(&use_site.block) {
        return Err("definition does not dominate use".into());
    }
    Ok(())
}
/// Check a deliberately small unsatisfiability certificate for a conjunction
/// of immutable Boolean SSA literals in the SAME invocation. A caller must
/// establish that each literal is a necessary condition of the modeled path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Literal {
    pub invocation: String,
    pub value_id: String,
    pub holds: bool,
}
pub fn verify_opposite_literals(conditions: &[Literal], left: usize, right: usize) -> Result<()> {
    let a = conditions.get(left).ok_or("invalid certificate index")?;
    let b = conditions.get(right).ok_or("invalid certificate index")?;
    if a.invocation.is_empty()
        || a.value_id.is_empty()
        || a.invocation != b.invocation
        || a.value_id != b.value_id
        || a.holds == b.holds
    {
        return Err("not opposite literals of one immutable SSA value".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diamond_and_same_block_order() {
        let cfg = Cfg::from([
            (
                "entry".into(),
                BTreeSet::from(["left".into(), "right".into()]),
            ),
            ("left".into(), BTreeSet::from(["join".into()])),
            ("right".into(), BTreeSet::from(["join".into()])),
            ("join".into(), BTreeSet::new()),
        ]);
        let s = |block: &str, ordinal| Site {
            block: block.into(),
            ordinal,
        };
        assert!(verify_def_use(&cfg, "entry", &s("entry", 0), &s("join", 0)).is_ok());
        assert!(verify_def_use(&cfg, "entry", &s("left", 0), &s("join", 0)).is_err());
        assert!(verify_def_use(&cfg, "entry", &s("join", 1), &s("join", 0)).is_err());
    }
    #[test]
    fn reject_same_spelling_in_distinct_frames_or_value_versions() {
        let a = Literal {
            invocation: "f:1".into(),
            value_id: "x:0".into(),
            holds: true,
        };
        let mut b = a.clone();
        b.holds = false;
        assert!(verify_opposite_literals(&[a.clone(), b.clone()], 0, 1).is_ok());
        b.invocation = "f:2".into();
        assert!(verify_opposite_literals(&[a.clone(), b.clone()], 0, 1).is_err());
        b.invocation = "f:1".into();
        b.value_id = "x:1".into();
        assert!(verify_opposite_literals(&[a, b], 0, 1).is_err());
    }
}
