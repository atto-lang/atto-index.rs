use atto_index::vector_entities::declarations;
use atto_index::vector_snapshot::{Entry, Profile, Scope, VectorStore};
use std::path::Path;

#[test]
fn checked_in_rust_java_declaration_inputs_match() {
    let cases = [
        (include_bytes!("parity/bools.atto").as_slice(), include_str!("parity/bools.rs.jsonl"), include_str!("parity/bools.java.jsonl")),
        (include_bytes!("parity/chain.atto").as_slice(), include_str!("parity/chain.rs.jsonl"), include_str!("parity/chain.java.jsonl")),
        (include_bytes!("parity/nested.atto").as_slice(), include_str!("parity/nested.rs.jsonl"), include_str!("parity/nested.java.jsonl")),
        (include_bytes!("parity/pay.atto").as_slice(), include_str!("parity/pay.rs.jsonl"), include_str!("parity/pay.java.jsonl")),
        (include_bytes!("parity/reassign.atto").as_slice(), include_str!("parity/reassign.rs.jsonl"), include_str!("parity/reassign.java.jsonl")),
    ];
    let mut total = 0;
    for (source, rust, java) in cases {
        let left = declarations(rust, source).unwrap();
        let right = declarations(java, source).unwrap();
        assert_eq!(left, right);
        assert!(declarations(rust, b"not the original source").is_err());
        total += left.len();
    }
    assert_eq!(total, 16);
}

fn inventory(code: usize) -> Vec<Entry> {
    (0..2).filter_map(|k| {
        let v = (code / 3usize.pow(k as u32)) % 3;
        (v != 0).then(|| Entry {
            kind: "symbol".into(),
            key: k.to_string(),
            input_sha256: format!("{v:064x}"),
            vector: if v == 1 { vec![1., 0.] } else { vec![0., 1.] },
        })
    }).collect()
}

/// Exhaustively enumerate three-state (absent/A/B) inventories for two
/// entities and two pinned commit scopes. 324 two-publication histories.
#[test]
fn finite_immutable_publication_oracle() {
    let p = Profile { model:"test", revision:"v1", template:"v1", dimensions:2 };
    let scopes = [
        Scope { repository:"synthetic", commit:"1111111111111111111111111111111111111111" },
        Scope { repository:"synthetic", commit:"2222222222222222222222222222222222222222" },
    ];
    for first in 0..18 {
        for second in 0..18 {
            let mut db = VectorStore::open(Path::new(":memory:")).unwrap();
            let mut expected = [None, None];
            for action in [first,second] {
                let scope = action / 9;
                let code = action % 9;
                let allowed = expected[scope].is_none() || expected[scope] == Some(code);
                assert_eq!(db.publish(&scopes[scope],&p,&inventory(code)).is_ok(),allowed);
                if allowed { expected[scope] = Some(code); }
                for i in 0..2 {
                    let hits = db.search(&scopes[i],&p,&[1.,0.],2);
                    if let Some(value) = expected[i] {
                        let mut actual: Vec<_> = hits.unwrap().into_iter().map(|h|(h.key,h.input_sha256)).collect();
                        actual.sort();
                        let mut want: Vec<_> = inventory(value).into_iter().map(|e|(e.key,e.input_sha256)).collect();
                        want.sort();
                        assert_eq!(actual,want);
                    } else { assert!(hits.is_err()); }
                }
            }
        }
    }
}
