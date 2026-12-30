//! Explicit shared byte-fixture qualification, not a guest compiler.
use atto_index::ontology_finite::{decode, DecodeError};
use std::io::{self, BufRead, Read};

fn nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => panic!("invalid fixture hex"),
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let expected_count = match args.as_slice() {
        [] => 2588,
        [mode] if mode == "grounding" => 516,
        _ => panic!("usage: ontology_finite_check [grounding]"),
    };
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut count = 0;
    loop {
        let mut line = Vec::new();
        let n = (&mut reader).take(140_000).read_until(b'\n', &mut line).expect("fixture read");
        if n == 0 {
            break;
        }
        assert!(n < 140_000 && line.pop() == Some(b'\n'), "fixture line cap");
        let text = std::str::from_utf8(&line).expect("fixture UTF-8");
        let mut fields = text.split('\t');
        let expected = fields.next().expect("expected status");
        let id = fields.next().expect("case id");
        let hex = fields.next().expect("hex").as_bytes();
        assert!(fields.next().is_none() && hex.len() % 2 == 0, "{id}: fixture shape");
        let bytes: Vec<_> = hex.chunks_exact(2).map(|b| 16 * nibble(b[0]) + nibble(b[1])).collect();
        let actual = match decode(&bytes) {
            Ok(_) => "COMPLETE",
            Err(DecodeError::Invalid) => "INVALID",
            Err(DecodeError::Indeterminate) => "INDETERMINATE",
        };
        assert_eq!(actual, expected, "{id}");
        count += 1;
        assert!(count <= expected_count, "unexpected extra fixture rows");
    }
    assert_eq!(count, expected_count, "incomplete corpus");
    println!("Rust finite ontology IR checks: {count}");
}
