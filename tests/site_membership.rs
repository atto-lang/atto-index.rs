use atto_index::{coverage::manifest_report, dependency_store::{capture_fact_digest, site_membership}, facts, ingest::{PreparedUnit, apply_refresh_with_identity}, store::Store, update::hex_sha256};

fn fixture(site: &str) -> Store {
    let mut unit = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
    let record = unit.records.iter_mut().find(|v| v["kind"] == "site").unwrap();
    record["id"] = serde_json::Value::String(site.into());
    let source = include_str!("fixtures/src/pay.atto").to_owned();
    let prepared = PreparedUnit { unit, size: source.len() as i64, source, mtime_ns: 1 };
    let mut store = Store::open_memory().unwrap();
    apply_refresh_with_identity(&mut store, 0, &[prepared], &[], Some("config")).unwrap();
    store
}

#[test]
fn membership_requires_exact_facts_not_only_unit_manifest() {
    let a = fixture("calculate_tax/1/site/0");
    let b = fixture("calculate_tax/1/site/1");
    let manifest_a = manifest_report(&a).unwrap();
    let manifest_b = manifest_report(&b).unwrap();
    assert_eq!(manifest_a["static_manifest_sha256"], manifest_b["static_manifest_sha256"]);
    let manifest = manifest_a["static_manifest_sha256"].as_str().unwrap();
    let facts_a = capture_fact_digest(&a).unwrap();
    let facts_b = capture_fact_digest(&b).unwrap();
    let config = hex_sha256(b"config");
    assert_ne!(facts_a, facts_b);
    assert!(site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/0").unwrap());
    assert!(!site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/1").unwrap());
    assert!(!site_membership(&b, manifest, &facts_b, &config, "src/pay.atto", "calculate_tax/1/site/0").unwrap());
    assert!(site_membership(&b, manifest, &facts_b, &config, "src/pay.atto", "calculate_tax/1/site/1").unwrap());
    assert!(site_membership(&b, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, &"f".repeat(64), &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, manifest, &facts_a, &hex_sha256(b"other"), "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, manifest, &facts_a, &config, "../pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/00").is_err());
}
