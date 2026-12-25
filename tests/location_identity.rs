use atto_index::{
    facts,
    ingest::replace_unit,
    query::{Index, Target},
    store::Store,
};

fn add(s: &mut Store, path: &str) {
    let mut unit = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
    unit.path = path.into();
    replace_unit(s, &unit, None, 0, 0).unwrap();
}

#[test]
fn literal_location_suffix_and_ambiguity() {
    let mut store = Store::open_memory().unwrap();
    add(&mut store, "first/pay.atto");
    add(&mut store, "second/pay.atto");
    add(&mut store, "third/a_b.atto");
    add(&mut store, "third/axb.atto");
    add(&mut store, "third/a%b.atto");
    let ix = Index::new(&store.conn);
    assert!(ix.resolve("pay.atto:7").is_err());
    assert_eq!(
        ix.resolve("first/pay.atto:7:2").unwrap(),
        vec![Target::Location {
            unit: "first/pay.atto".into(),
            line: 7,
            col: Some(2)
        }]
    );
    for (input, path) in [
        ("a_b.atto:1", "third/a_b.atto"),
        ("a%b.atto:1", "third/a%b.atto"),
        ("axb.atto:1", "third/axb.atto"),
    ] {
        assert_eq!(
            ix.resolve(input).unwrap(),
            vec![Target::Location {
                unit: path.into(),
                line: 1,
                col: None
            }]
        );
    }
    assert!(ix.resolve("PAY.atto:7").is_err());
}

#[test]
fn malformed_locations_and_overflow_are_errors() {
    let mut store = Store::open_memory().unwrap();
    add(&mut store, "src/pay.atto");
    let ix = Index::new(&store.conn);
    for query in [
        "pay.atto:0",
        "pay.atto:-1",
        "pay.atto:7:0",
        "pay.atto:7:x",
        "pay.atto:7:1:2",
        "pay.atto:no",
        "process/99999999999999999999999999999",
    ] {
        assert!(ix.resolve(query).is_err(), "{query}");
    }
}
