// Standalone Rust host test driver, deliberately independent of cargo dependencies.
#[path = "../../src/ontology_finite.rs"]
mod ontology_finite;
use ontology_finite::{decode, DecodeError};
use std::io::{self, BufRead};

fn main() {
    let mut count = 0usize;
    for line in io::stdin().lock().lines() {
        let line = line.expect("fixture I/O");
        let row: Vec<_> = line.split('\t').collect();
        assert_eq!(row.len(), 3, "fixture framing");
        assert_eq!(row[2].len() % 2, 0, "hex framing");
        let bytes: Vec<u8> = row[2].as_bytes().chunks_exact(2).map(|pair| {
            let s = std::str::from_utf8(pair).expect("hex ASCII");
            u8::from_str_radix(s, 16).expect("hex digit")
        }).collect();
        let actual = match decode(&bytes) {
            Ok(doc) => {
                // Read the decoded rule fields as well as the status.
                for rule in &doc.rules {
                    assert!(!rule.id.is_empty() && !rule.head.is_empty());
                    assert!(rule.body.iter().all(|atom| !atom.is_empty()));
                }
                "COMPLETE"
            }
            Err(DecodeError::Invalid) => "INVALID",
            Err(DecodeError::Indeterminate) => "INDETERMINATE",
        };
        assert_eq!(actual, row[0], "{}", row[1]);
        count += 1;
    }
    assert_eq!(count, 3104);
    println!("Rust finite ontology host checks: {count}");
}
