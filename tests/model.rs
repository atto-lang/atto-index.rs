//! Bounded exhaustive model check of the store's incrementality contract.
//!
//! State space: 3 units {a, b, c}. Each unit is absent, v0 or v1. The
//! operations are replace(u, v0), replace(u, v1), remove(u), and
//! replace_failing(u), a well-formed unit that violates a store constraint
//! mid-transaction. Every operation sequence of length <= 3 is enumerated
//! (12 + 144 + 1728 = 1884 sequences). After every step:
//!
//! * P1 incremental = clean: the normalized store equals a store built from
//!   scratch from the model state;
//! * P2 isolation: rows of units the operation did not touch keep their
//!   rowids and generation;
//! * P3 atomicity: a failing operation leaves the store byte-for-byte
//!   (normalized and rowid-wise) unchanged.
//!
//! This is a finite-state proof of the contract for the bounded space, not
//! a general proof. The unit facts are real compiler output, relabeled per
//! unit.

use std::collections::BTreeMap;
use std::path::Path;

use atto_index::facts::{self, Unit};
use atto_index::ingest::replace_unit;
use atto_index::store::Store;

const UNITS: [&str; 3] = ["src/a.atto", "src/b.atto", "src/c.atto"];

#[derive(Clone, Copy, Debug)]
enum Op {
    Put(usize, usize),
    Remove(usize),
    Fail(usize),
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

fn versions() -> Vec<String> {
    vec![fixture("pay.jsonl"), fixture("pay_v2.jsonl")]
}

fn unit_for(text: &str, path: &str) -> Unit {
    let mut u = facts::parse(text).unwrap();
    u.path = path.to_string();
    u
}

fn failing_unit(text: &str, path: &str) -> Unit {
    let mut u = unit_for(text, path);
    let dup = u
        .records
        .iter()
        .find(|r| r["kind"] == "function")
        .unwrap()
        .clone();
    u.records.push(dup); // duplicate primary key -> constraint failure mid-transaction
    u
}

fn normalized(store: &Store) -> Vec<String> {
    let mut out = Vec::new();
    for t in [
        "functions",
        "bindings",
        "refs",
        "field_refs",
        "calls",
        "flows",
        "guards",
        "sites",
    ] {
        let sql = format!("SELECT u.path, t.* FROM {t} t JOIN units u ON u.id = t.unit_id");
        let mut st = store.conn.prepare(&sql).unwrap();
        let n = st.column_count();
        let rows = st
            .query_map([], |r| {
                let mut s = String::from(t);
                for i in 0..n {
                    if st_col_is_unit_id(i) {
                        continue;
                    }
                    let v: rusqlite::types::Value = r.get(i)?;
                    s.push_str(&format!("|{v:?}"));
                }
                Ok(s)
            })
            .unwrap();
        out.extend(rows.map(Result::unwrap));
    }
    let mut st = store
        .conn
        .prepare("SELECT path, sha256, outcome FROM units")
        .unwrap();
    out.extend(
        st.query_map([], |r| {
            Ok(format!(
                "unit|{}|{}|{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?
            ))
        })
        .unwrap()
        .map(Result::unwrap),
    );
    out.sort();
    out
}

/// Column 1 of `t.*` is `unit_id` in every fact table (column 0 is u.path).
fn st_col_is_unit_id(i: usize) -> bool {
    i == 1
}

/// rowids + generation of every row belonging to `path`.
fn rows_of(store: &Store, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in [
        "functions",
        "bindings",
        "refs",
        "field_refs",
        "calls",
        "flows",
        "guards",
        "sites",
    ] {
        let sql = format!("SELECT t.rowid, u.generation FROM {t} t JOIN units u ON u.id = t.unit_id WHERE u.path = ?1 ORDER BY t.rowid");
        let mut st = store.conn.prepare(&sql).unwrap();
        out.extend(
            st.query_map([path], |r| {
                Ok(format!(
                    "{t}:{}:{}",
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?
                ))
            })
            .unwrap()
            .map(Result::unwrap),
        );
    }
    out
}

fn clean(model: &BTreeMap<usize, usize>, vs: &[String]) -> Vec<String> {
    let mut s = Store::open_memory().unwrap();
    for (u, v) in model {
        replace_unit(&mut s, &unit_for(&vs[*v], UNITS[*u]), None, 0, 0).unwrap();
    }
    normalized(&s)
}

fn ops() -> Vec<Op> {
    let mut v = Vec::new();
    for u in 0..UNITS.len() {
        v.push(Op::Put(u, 0));
        v.push(Op::Put(u, 1));
        v.push(Op::Remove(u));
        v.push(Op::Fail(u));
    }
    v
}

fn check_sequence(seq: &[Op], vs: &[String]) {
    let mut store = Store::open_memory().unwrap();
    let mut model: BTreeMap<usize, usize> = BTreeMap::new();
    for (step, op) in seq.iter().enumerate() {
        let touched = match op {
            Op::Put(u, _) | Op::Remove(u) | Op::Fail(u) => *u,
        };
        let before_norm = normalized(&store);
        let before_rows: Vec<Vec<String>> = UNITS.iter().map(|p| rows_of(&store, p)).collect();
        match *op {
            Op::Put(u, v) => {
                replace_unit(&mut store, &unit_for(&vs[v], UNITS[u]), None, 0, 0).unwrap();
                model.insert(u, v);
            }
            Op::Remove(u) => {
                store.remove_units(&[UNITS[u].to_string()]).unwrap();
                model.remove(&u);
            }
            Op::Fail(u) => {
                let r = replace_unit(&mut store, &failing_unit(&vs[0], UNITS[u]), None, 0, 0);
                assert!(r.is_err(), "{seq:?} step {step}: failing unit was accepted");
                // P3 atomicity
                assert_eq!(
                    normalized(&store),
                    before_norm,
                    "{seq:?} step {step}: failed op changed facts"
                );
                for (i, p) in UNITS.iter().enumerate() {
                    assert_eq!(
                        rows_of(&store, p),
                        before_rows[i],
                        "{seq:?} step {step}: failed op moved rows of {p}"
                    );
                }
            }
        }
        // P1 incremental = clean
        assert_eq!(
            normalized(&store),
            clean(&model, vs),
            "{seq:?} step {step}: incremental != clean"
        );
        // P2 isolation
        for (i, p) in UNITS.iter().enumerate() {
            if i != touched {
                assert_eq!(
                    rows_of(&store, p),
                    before_rows[i],
                    "{seq:?} step {step}: untouched unit {p} rewritten"
                );
            }
        }
    }
}

#[test]
fn bounded_exhaustive_incrementality_model() {
    let vs = versions();
    let all = ops();
    let mut checked = 0usize;
    let mut stack: Vec<Vec<Op>> = all.iter().map(|o| vec![*o]).collect();
    while let Some(seq) = stack.pop() {
        check_sequence(&seq, &vs);
        checked += 1;
        if seq.len() < 3 {
            for o in &all {
                let mut s = seq.clone();
                s.push(*o);
                stack.push(s);
            }
        }
    }
    assert_eq!(checked, 12 + 144 + 1728);
    eprintln!(
        "model: {checked} sequences checked (P1 incremental=clean, P2 isolation, P3 atomicity)"
    );
}
