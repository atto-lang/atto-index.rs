use atto_index::{
    facts,
    ingest::{apply_refresh, PreparedUnit},
    store::Store,
};
fn fixture(name: &str, source: &str) -> PreparedUnit {
    let unit =
        facts::parse(&std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()).unwrap();
    let source = std::fs::read_to_string(format!("tests/fixtures/src/{source}")).unwrap();
    PreparedUnit {
        size: source.len() as i64,
        mtime_ns: 1,
        unit,
        source,
    }
}
#[test]
fn refresh_is_one_generation_and_stale_writer_cannot_commit() {
    let mut s = Store::open_memory().unwrap();
    let (_, _, g) = apply_refresh(
        &mut s,
        0,
        &[
            fixture("pay.jsonl", "pay.atto"),
            fixture("actors.jsonl", "actors.atto"),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(g, 1);
    let generations: i64 = s
        .conn
        .query_row("SELECT count(DISTINCT generation) FROM units", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(generations, 1);
    assert_eq!(apply_refresh(&mut s, 1, &[], &[]).unwrap(), (0, 0, 1));
    assert!(apply_refresh(&mut s, 0, &[], &["src/pay.atto".into()]).is_err());
    assert_eq!(s.generation().unwrap(), 1);
}
#[test]
fn failed_second_unit_rolls_back_first_and_deletion() {
    let mut s = Store::open_memory().unwrap();
    apply_refresh(&mut s, 0, &[fixture("pay.jsonl", "pay.atto")], &[]).unwrap();
    let mut bad = fixture("actors.jsonl", "actors.atto");
    let duplicate = bad
        .unit
        .records
        .iter()
        .find(|r| r["kind"] == "function")
        .unwrap()
        .clone();
    bad.unit.records.push(duplicate);
    assert!(apply_refresh(
        &mut s,
        1,
        &[fixture("pay_v2.jsonl", "pay_v2.atto"), bad],
        &[]
    )
    .is_err());
    assert_eq!(s.generation().unwrap(), 1);
    let hash: String = s
        .conn
        .query_row(
            "SELECT sha256 FROM units WHERE path='src/pay.atto'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hash, fixture("pay.jsonl", "pay.atto").unit.sha256);
    assert!(apply_refresh(
        &mut s,
        1,
        &[fixture("actors.jsonl", "actors.atto")],
        &["missing.atto".into()]
    )
    .is_err());
    assert_eq!(s.generation().unwrap(), 1);
}

#[test]
fn compiler_identity_change_cannot_reuse_prior_units() {
    use atto_index::ingest::apply_refresh_with_identity;
    let mut s = Store::open_memory().unwrap();
    assert_eq!(
        apply_refresh_with_identity(
            &mut s,
            0,
            &[
                fixture("pay.jsonl", "pay.atto"),
                fixture("actors.jsonl", "actors.atto")
            ],
            &[],
            Some("a")
        )
        .unwrap()
        .2,
        1
    );
    assert_eq!(
        apply_refresh_with_identity(&mut s, 1, &[], &[], Some("a")).unwrap(),
        (0, 0, 1)
    );
    assert!(apply_refresh_with_identity(
        &mut s,
        1,
        &[fixture("pay.jsonl", "pay.atto")],
        &[],
        Some("b")
    )
    .is_err());
    assert_eq!(s.generation().unwrap(), 1);
    assert_eq!(
        apply_refresh_with_identity(
            &mut s,
            1,
            &[fixture("pay.jsonl", "pay.atto")],
            &["src/actors.atto".into()],
            Some("b")
        )
        .unwrap()
        .2,
        2
    );
}

#[test]
fn identical_fact_retransmission_is_write_free_and_divergence_rejected() {
    let mut s = Store::open_memory().unwrap();
    let first = fixture("pay.jsonl", "pay.atto");
    apply_refresh(&mut s, 0, &[first], &[]).unwrap();
    s.conn.execute_batch("CREATE TRIGGER deny_rewrite BEFORE DELETE ON units BEGIN SELECT RAISE(ABORT,'unexpected rewrite'); END;").unwrap();
    let mut same = fixture("pay.jsonl", "pay.atto");
    same.unit.records.reverse();
    assert_eq!(apply_refresh(&mut s, 1, &[same], &[]).unwrap(), (0, 0, 1));
    let mut wrong = fixture("pay.jsonl", "pay.atto");
    wrong.unit.records.pop();
    assert!(apply_refresh(&mut s, 1, &[wrong], &[])
        .unwrap_err()
        .contains("divergent"));
    assert_eq!(s.generation().unwrap(), 1);
}
