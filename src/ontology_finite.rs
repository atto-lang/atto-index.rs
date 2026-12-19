//! Host-only parser for the candidate ATTO-ONTOLOGY-FINITE/1 data subset.
//! Mirrors atto-spec #847; accepted bytes are not trusted facts or authorization.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    Invalid,
    Indeterminate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    pub id: String,
    pub head: Vec<String>,
    pub body: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FiniteOntology {
    pub constants: BTreeMap<String, String>,
    pub relations: BTreeMap<String, Vec<String>>,
    pub facts: Vec<Vec<String>>,
    pub rules: Vec<Rule>,
}

fn identifier(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(b))
}

fn variable(s: &str) -> bool {
    let bytes = s.as_bytes();
    (2..=64).contains(&bytes.len())
        && bytes[0] == b'?'
        && (bytes[1].is_ascii_alphabetic() || bytes[1] == b'_')
        && bytes[1..].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn atom(
    doc: &FiniteOntology,
    terms: &[&str],
    env: &mut BTreeMap<String, String>,
    ground: bool,
    head: bool,
) -> Result<(), DecodeError> {
    let signature = doc.relations.get(*terms.first().ok_or(DecodeError::Invalid)?)
        .ok_or(DecodeError::Invalid)?;
    if terms.len() != signature.len() + 1 {
        return Err(DecodeError::Invalid);
    }
    for (&term, ty) in terms[1..].iter().zip(signature) {
        if !ground && variable(term) {
            match env.get(term) {
                Some(prior) if prior == ty => {}
                Some(_) => return Err(DecodeError::Invalid),
                None if head => return Err(DecodeError::Invalid),
                None => {
                    env.insert(term.to_owned(), ty.clone());
                }
            }
        } else if doc.constants.get(term) != Some(ty) {
            return Err(DecodeError::Invalid);
        }
    }
    Ok(())
}

fn owned(terms: &[&str]) -> Vec<String> {
    terms.iter().map(|s| (*s).to_owned()).collect()
}

/// No file I/O or external resolution. Callers must bound input acquisition.
/// Invalid or exhausted decoding returns no partial document.
pub fn decode(bytes: &[u8]) -> Result<FiniteOntology, DecodeError> {
    use DecodeError::{Indeterminate, Invalid};
    if bytes.len() > 65_536 {
        return Err(Indeterminate);
    }
    if !bytes.ends_with(b"\n")
        || !bytes.iter().all(|b| *b == b'\n' || (0x21..=0x7e).contains(b))
    {
        return Err(Invalid);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Invalid)?;
    let mut lines = text[..text.len() - 1].split('\n');
    if lines.next() != Some("ATTO-ONTOLOGY-FINITE/1") {
        return Err(Invalid);
    }
    if lines.clone().count() > 512 {
        return Err(Indeterminate);
    }
    let mut doc = FiniteOntology::default();
    let mut rule_ids = BTreeSet::new();
    let mut prior: Option<(usize, &str)> = None;
    for line in lines {
        if line.len() > 1024 {
            return Err(Indeterminate);
        }
        let fields: Vec<&str> = line.split('|').collect();
        if fields.iter().any(|s| s.is_empty()) {
            return Err(Invalid);
        }
        let tag = match fields[0] {
            "C" => 0,
            "R" => 1,
            "F" => 2,
            "Q" => 3,
            _ => return Err(Invalid),
        };
        if prior.is_some_and(|p| p >= (tag, line)) {
            return Err(Invalid);
        }
        prior = Some((tag, line));
        match tag {
            0 => {
                if fields.len() != 3 || !fields[1..].iter().all(|s| identifier(s)) {
                    return Err(Invalid);
                }
                if doc.constants.insert(fields[1].into(), fields[2].into()).is_some() {
                    return Err(Invalid);
                }
            }
            1 => {
                if fields.len() > 10 {
                    return Err(Indeterminate);
                }
                if fields.len() < 2 || !fields[1..].iter().all(|s| identifier(s)) {
                    return Err(Invalid);
                }
                if doc.relations.insert(fields[1].into(), owned(&fields[2..])).is_some() {
                    return Err(Invalid);
                }
            }
            2 => {
                atom(&doc, &fields[1..], &mut BTreeMap::new(), true, false)?;
                doc.facts.push(owned(&fields[1..]));
            }
            _ => {
                if fields.len() > 11 {
                    return Err(Indeterminate);
                }
                if fields.len() < 3 || !identifier(fields[1]) || !rule_ids.insert(fields[1]) {
                    return Err(Invalid);
                }
                let mut env = BTreeMap::new();
                let mut body = Vec::new();
                for raw in &fields[3..] {
                    let terms: Vec<&str> = raw.split(',').collect();
                    atom(&doc, &terms, &mut env, false, false)?;
                    body.push(owned(&terms));
                }
                let head: Vec<&str> = fields[2].split(',').collect();
                atom(&doc, &head, &mut env, false, true)?;
                doc.rules.push(Rule {
                    id: fields[1].into(),
                    head: owned(&head),
                    body,
                });
            }
        }
    }
    Ok(doc)
}

/// Resource limits for the reference evaluator, not a process-wide sandbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClosureBudget {
    pub facts: usize,
    pub bindings: usize,
    pub work: usize,
}

/// Closed over the admitted positive rules only. Neither set is authoritative,
/// and absence is not false (the wire profile has no completeness declaration).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Closure {
    pub asserted: BTreeSet<Vec<String>>,
    pub derived: BTreeSet<Vec<String>>,
    pub work_used: usize,
}

fn charge(left: &mut usize) -> Result<(), DecodeError> {
    *left = left.checked_sub(1).ok_or(DecodeError::Indeterminate)?;
    Ok(())
}

/// Bounded least fixed point over validated canonical wire bytes. Re-decode at
/// the boundary instead of trusting a caller-mutable FiniteOntology. A limit
/// hit never returns partial success, and no rules can call host code.
pub fn positive_closure(bytes: &[u8], budget: ClosureBudget) -> Result<Closure, DecodeError> {
    use DecodeError::{Indeterminate, Invalid};
    if !(1..=4096).contains(&budget.facts)
        || !(1..=4096).contains(&budget.bindings)
        || !(1..=1_000_000).contains(&budget.work)
    {
        return Err(Indeterminate);
    }
    let doc = decode(bytes)?;
    let asserted: BTreeSet<_> = doc.facts.into_iter().collect();
    if asserted.len() > budget.facts {
        return Err(Indeterminate);
    }
    let mut all = asserted.clone();
    let mut left = budget.work;
    loop {
        // Rules in a round see only the preceding snapshot. Keep new facts
        // bounded before insertion, not after materializing an unbounded join.
        let mut next = BTreeSet::new();
        for rule in &doc.rules {
            charge(&mut left)?;
            let mut envs = BTreeSet::from([BTreeMap::<String, String>::new()]);
            for pattern in &rule.body {
                let mut joined = BTreeSet::new();
                for env in &envs {
                    for fact in &all {
                        charge(&mut left)?;
                        if fact[0] != pattern[0] {
                            continue;
                        }
                        let mut candidate = env.clone();
                        let mut matched = true;
                        for (term, value) in pattern[1..].iter().zip(&fact[1..]) {
                            if variable(term) {
                                match candidate.get(term) {
                                    Some(previous) if previous != value => {
                                        matched = false;
                                        break;
                                    }
                                    Some(_) => {}
                                    None => {
                                        candidate.insert(term.clone(), value.clone());
                                    }
                                }
                            } else if term != value {
                                matched = false;
                                break;
                            }
                        }
                        if matched && joined.insert(candidate) && joined.len() > budget.bindings {
                            return Err(Indeterminate);
                        }
                    }
                }
                envs = joined;
                if envs.is_empty() {
                    break;
                }
            }
            for env in envs {
                charge(&mut left)?;
                let mut fact = Vec::with_capacity(rule.head.len());
                for term in &rule.head {
                    if variable(term) {
                        fact.push(env.get(term).ok_or(Invalid)?.clone());
                    } else {
                        fact.push(term.clone());
                    }
                }
                if !all.contains(&fact) && next.insert(fact)
                    && all.len() + next.len() > budget.facts
                {
                    return Err(Indeterminate);
                }
            }
        }
        if next.is_empty() {
            return Ok(Closure {
                derived: all.difference(&asserted).cloned().collect(),
                asserted,
                work_used: budget.work - left,
            });
        }
        all.extend(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "ATTO-ONTOLOGY-FINITE/1\nC|a|N\nC|b|N\nR|edge|N|N\nR|reach|N|N\nF|edge|a|b\nQ|base|reach,?x,?y|edge,?x,?y\n";

    #[test]
    fn canonical_document_and_empty_profile() {
        let doc = decode(BASE.as_bytes()).unwrap();
        assert_eq!(doc.constants.len(), 2);
        assert_eq!(doc.facts.len(), 1);
        assert_eq!(doc.rules[0].id, "base");
        assert_eq!(decode(b"ATTO-ONTOLOGY-FINITE/1\n"), Ok(FiniteOntology::default()));
        assert!(decode(b"ATTO-ONTOLOGY-FINITE/1\nR|p\nQ|rule|p\n").is_ok());
    }

    #[test]
    fn rejects_malformed_types_order_and_unsafe_rules() {
        for bad in [
            BASE.replace("FINITE/1", "FINITE/2"),
            BASE.replace("C|a|N\n", "C|a|N\nC|a|Other\n"),
            BASE.replace("F|edge|a|b", "F|edge|a|z"),
            BASE.replace("F|edge|a|b", "F|edge|?x|b"),
            BASE.replace("reach,?x,?y", "reach,?x,?z"),
            BASE.replace("C|b|N", "C|b|Other"),
            BASE.replace("C|a|N\nC|b|N", "C|b|N\nC|a|N"),
            BASE.replace('\n', "\r\n"),
            BASE.trim_end().into(),
            BASE.replace("C|a|N", "C|é|N"),
        ] {
            assert_eq!(decode(bad.as_bytes()), Err(DecodeError::Invalid), "{bad}");
        }
    }

    #[test]
    fn resource_caps_are_not_success() {
        assert_eq!(decode(&vec![b'x'; 65_537]), Err(DecodeError::Indeterminate));
        let records = format!("ATTO-ONTOLOGY-FINITE/1\n{}", "C|a|N\n".repeat(513));
        assert_eq!(decode(records.as_bytes()), Err(DecodeError::Indeterminate));
        let arity = format!("ATTO-ONTOLOGY-FINITE/1\nR|p{}\n", "|N".repeat(9));
        assert_eq!(decode(arity.as_bytes()), Err(DecodeError::Indeterminate));
        let body = format!("ATTO-ONTOLOGY-FINITE/1\nR|p\nQ|r|p{}\n", "|p".repeat(9));
        assert_eq!(decode(body.as_bytes()), Err(DecodeError::Indeterminate));
    }

    #[test]
    fn bounded_graph_corpus_and_duplicate_mutants() {
        let ids = ["a", "b", "c"];
        for mask in 0u16..512 {
            let mut wire = String::from("ATTO-ONTOLOGY-FINITE/1\nC|a|N\nC|b|N\nC|c|N\nR|e|N|N\n");
            for i in 0..9 {
                if mask & (1 << i) != 0 {
                    wire.push_str(&format!("F|e|{}|{}\n", ids[i / 3], ids[i % 3]));
                }
            }
            let doc = decode(wire.as_bytes()).unwrap();
            assert_eq!(doc.facts.len(), mask.count_ones() as usize);
            let mutant = wire.replace("C|a|N\n", "C|a|N\nC|a|N\n");
            assert_eq!(decode(mutant.as_bytes()), Err(DecodeError::Invalid));
        }
    }

    fn closure_budget() -> ClosureBudget {
        ClosureBudget { facts: 128, bindings: 128, work: 100_000 }
    }

    #[test]
    fn exhaustive_reachability_against_warshall() {
        let ids = ["a", "b", "c"];
        for mask in 0u16..512 {
            let mut wire = String::from("ATTO-ONTOLOGY-FINITE/1\nC|a|N\nC|b|N\nC|c|N\nR|e|N|N\nR|r|N|N\n");
            let mut expected = [[false; 3]; 3];
            for i in 0..9 {
                if mask & (1 << i) != 0 {
                    expected[i / 3][i % 3] = true;
                    wire.push_str(&format!("F|e|{}|{}\n", ids[i / 3], ids[i % 3]));
                }
            }
            wire.push_str("Q|b|r,?x,?y|e,?x,?y\nQ|t|r,?x,?z|r,?x,?y|e,?y,?z\n");
            for k in 0..3 {
                for i in 0..3 {
                    for j in 0..3 {
                        expected[i][j] |= expected[i][k] && expected[k][j];
                    }
                }
            }
            let result = positive_closure(wire.as_bytes(), closure_budget()).unwrap();
            for i in 0..3 {
                for j in 0..3 {
                    let fact = vec!["r".into(), ids[i].into(), ids[j].into()];
                    assert_eq!(result.derived.contains(&fact), expected[i][j], "mask {mask}");
                }
            }
            assert_eq!(result.asserted.len(), mask.count_ones() as usize);
            assert!(result.derived.is_disjoint(&result.asserted));
            assert_eq!(result, positive_closure(wire.as_bytes(), closure_budget()).unwrap());
        }
    }

    #[test]
    fn exhaustion_and_ground_rules() {
        let result = positive_closure(BASE.as_bytes(), closure_budget()).unwrap();
        assert!(result.derived.contains(&vec!["reach".into(), "a".into(), "b".into()]));
        for budget in [
            ClosureBudget { work: 1, ..closure_budget() },
            ClosureBudget { facts: 1, ..closure_budget() },
        ] {
            assert_eq!(positive_closure(BASE.as_bytes(), budget), Err(DecodeError::Indeterminate));
        }
        let wire = b"ATTO-ONTOLOGY-FINITE/1\nC|a|N\nC|b|N\nR|e|N|N\nR|p\nF|e|a|b\nQ|ground|p\nQ|loop|p|e,?x,?x\n";
        let result = positive_closure(wire, closure_budget()).unwrap();
        assert_eq!(result.derived, BTreeSet::from([vec!["p".into()]]));
        let without_ground = b"ATTO-ONTOLOGY-FINITE/1\nC|a|N\nC|b|N\nR|e|N|N\nR|p\nF|e|a|b\nQ|loop|p|e,?x,?x\n";
        assert!(positive_closure(without_ground, closure_budget()).unwrap().derived.is_empty());
        let joins = b"ATTO-ONTOLOGY-FINITE/1\nC|a|N\nC|b|N\nR|e|N\nR|p|N\nF|e|a\nF|e|b\nQ|r|p,?x|e,?x\n";
        assert_eq!(positive_closure(joins, ClosureBudget { bindings: 1, ..closure_budget() }), Err(DecodeError::Indeterminate));
    }
}


#[cfg(test)]
mod refinement {
    use super::*;

    fn budget() -> ClosureBudget {
        ClosureBudget { facts: 4096, bindings: 4096, work: 1_000_000 }
    }

    #[test]
    fn every_two_atom_program_matches_intersection_of_closed_models() {
        let ids = ["a", "b"];
        let mut cases = 0;
        let mut witnesses = 0;
        for program in 0u16..256 {
            for initial in 0u16..4 {
                let mut least = 3;
                for model in 0u16..4 {
                    if model & initial != initial { continue; }
                    let closed = (0..8).all(|i| {
                        program & (1 << i) == 0
                            || (model & (i & 3)) != (i & 3)
                            || model & (1 << (i >> 2)) != 0
                    });
                    if closed { least &= model; witnesses += 1; }
                }
                let mut wire = String::from("ATTO-ONTOLOGY-FINITE/1\nR|a\nR|b\n");
                for (i, id) in ids.iter().enumerate() {
                    if initial & (1 << i) != 0 { wire.push_str(&format!("F|{id}\n")); }
                }
                for i in 0usize..8 {
                    if program & (1 << i) == 0 { continue; }
                    wire.push_str(&format!("Q|r{i}|{}", ids[i >> 2]));
                    for (j, id) in ids.iter().enumerate() {
                        if i & (1 << j) != 0 { wire.push_str(&format!("|{id}")); }
                    }
                    wire.push('\n');
                }
                let got = positive_closure(wire.as_bytes(), budget()).unwrap();
                let expected: BTreeSet<_> = ids.iter().enumerate()
                    .filter(|(i, _)| least & (1u16 << *i) != 0)
                    .map(|(_, id)| vec![(*id).to_owned()]).collect();
                let actual: BTreeSet<_> = got.asserted.union(&got.derived).cloned().collect();
                assert_eq!(actual, expected, "program {program}, initial {initial}");
                assert!(got.asserted.is_disjoint(&got.derived));
                if got.work_used > 1 {
                    let cut = ClosureBudget { work: got.work_used - 1, ..budget() };
                    assert_eq!(positive_closure(wire.as_bytes(), cut), Err(DecodeError::Indeterminate));
                    let exact = ClosureBudget { work: got.work_used, ..budget() };
                    assert_eq!(positive_closure(wire.as_bytes(), exact).unwrap(), got);
                }
                cases += 1;
            }
        }
        assert_eq!((cases, witnesses), (1024, 1344));
    }

    fn value<'a>(t: &'a str, x: &'a str, y: &'a str) -> &'a str {
        match t { "?x" => x, "?y" => y, _ => t }
    }
    fn ty(t: &str) -> &str { if t == "a" { "A" } else { "B" } }

    #[test]
    fn typed_rule_grounding_and_all_four_initial_subsets() {
        let types = ["A", "B"];
        let terms = ["a", "b", "?x", "?y"];
        let ids = ["a", "b"];
        let mut cases = 0;
        let mut accepted = 0;
        for a in types { for b in types { for c in types {
            for h in terms { for l in terms { for r in terms {
                let mut assignments = Vec::new();
                for x in ids { for y in ids {
                    if ty(value(h,x,y)) == a && ty(value(l,x,y)) == b && ty(value(r,x,y)) == c {
                        assignments.push((x,y));
                    }
                }}
                let legal = (!h.starts_with('?') || h == l || h == r) && !assignments.is_empty();
                for mask in 0..4 {
                    let p = if b == "A" { "a" } else { "b" };
                    let q = if c == "A" { "a" } else { "b" };
                    let mut wire = format!("ATTO-ONTOLOGY-FINITE/1\nC|a|A\nC|b|B\nR|h|{a}\nR|p|{b}\nR|q|{c}\n");
                    if mask & 1 != 0 { wire.push_str(&format!("F|p|{p}\n")); }
                    if mask & 2 != 0 { wire.push_str(&format!("F|q|{q}\n")); }
                    wire.push_str(&format!("Q|r|h,{h}|p,{l}|q,{r}\n"));
                    let got = positive_closure(wire.as_bytes(), budget());
                    if !legal { assert_eq!(got, Err(DecodeError::Invalid)); }
                    else {
                        let got = got.unwrap();
                        let mut expected = BTreeSet::new();
                        if mask & 1 != 0 { expected.insert(vec!["p".to_owned(), p.to_owned()]); }
                        if mask & 2 != 0 { expected.insert(vec!["q".to_owned(), q.to_owned()]); }
                        if mask == 3 {
                            for &(x,y) in &assignments {
                                if value(l,x,y) == p && value(r,x,y) == q {
                                    expected.insert(vec!["h".to_owned(), value(h,x,y).to_owned()]);
                                }
                            }
                        }
                        let actual: BTreeSet<_> = got.asserted.union(&got.derived).cloned().collect();
                        assert_eq!(actual, expected, "{wire}");
                        accepted += 1;
                    }
                    cases += 1;
                }
            }}}
        }}}
        assert_eq!((cases, accepted), (2048, 400));
    }
}
