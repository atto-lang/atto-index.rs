//! Exhaustive bounded multiset checks over actual compiler-derived fixture records.
use serde_json::Value;
use std::collections::BTreeMap;

#[test]
fn position_free_multiset_equivalence_and_multiplicity() {
    let raw = include_str!("parity/pay.rs.jsonl");
    let records: Vec<Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut by_function: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for r in &records {
        if r["kind"] == "ref" {
            by_function
                .entry(r["fn"].as_str().unwrap().into())
                .or_default()
                .push(r.clone());
        }
    }
    let (owner, refs) = by_function
        .iter()
        .find(|(_, r)| {
            r.iter().any(|x| {
                r.iter()
                    .any(|y| x["binding"] != y["binding"] || x["access"] != y["access"])
            })
        })
        .expect("fixture must contain two semantically distinct references to one function");
    let f = records
        .iter()
        .find(|r| r["kind"] == "function" && r["id"].as_str() == Some(owner.as_str()))
        .unwrap();
    let a = &refs[0];
    let b = refs
        .iter()
        .find(|x| x["binding"] != a["binding"] || x["access"] != a["access"])
        .unwrap();
    let build = |n: usize, m: usize, reverse: bool| {
        let mut h = records[0].clone();
        // Position precision and producer are intentionally outside this comparison.
        h["compiler"] = Value::from(if reverse { "test-right" } else { "test-left" });
        let mut rows = vec![h, f.clone()];
        let mut repeated = vec![a.clone(); n];
        repeated.extend(vec![b.clone(); m]);
        if reverse {
            repeated.reverse();
            for r in &mut repeated {
                r["line"] = Value::from(100);
            }
        }
        rows.extend(repeated);
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut cases = 0;
    for n in 0usize..=3 {
        for m in 0usize..=3 {
            for p in 0usize..=3 {
                for q in 0usize..=3 {
                    let v = atto_index::parity::compare(&build(n, m, false), &build(p, q, true))
                        .unwrap();
                    assert_eq!(v["equal"].as_bool(), Some(n == p && m == q));
                    assert_eq!(
                        v["only_left"].as_array().unwrap().len(),
                        n.saturating_sub(p) + m.saturating_sub(q)
                    );
                    assert_eq!(
                        v["only_right"].as_array().unwrap().len(),
                        p.saturating_sub(n) + q.saturating_sub(m)
                    );
                    let matched = v["by_kind"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|k| k["matched"].as_u64().unwrap())
                        .sum::<u64>();
                    assert_eq!(matched, 2 + (n.min(p) + m.min(q)) as u64);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 256);
}
