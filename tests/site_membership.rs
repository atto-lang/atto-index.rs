use atto_index::{coverage::manifest_report, dependency_store::{capture_fact_digest, capture_site_snapshot, site_membership, site_pins}, facts, ingest::{PreparedUnit, apply_refresh_with_identity}, store::Store, update::hex_sha256};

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
    // A function is a site too: an actor's turn starts before its first statement.
    assert!(site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1").unwrap());
    assert!(!site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/2").unwrap());
    assert!(!site_membership(&a, manifest, &facts_a, &config, "src/other.atto", "calculate_tax/1").unwrap());
    assert!(site_membership(&a, manifest, &facts_b, &config, "src/pay.atto", "calculate_tax/1").is_err());
    for key in ["", "calculate_tax", "calculate_tax/", "/1", "calculate_tax/01", "calculate_tax/1/2", "calculate_tax/1~"] {
        assert!(site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", key).is_err(), "{key}");
    }
    assert!(site_membership(&b, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, &"f".repeat(64), &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, manifest, &facts_a, &hex_sha256(b"other"), "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, manifest, &facts_a, &config, "../pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(site_membership(&a, manifest, &facts_a, &config, "src/pay.atto", "calculate_tax/1/site/00").is_err());
}

#[test]
fn exported_manifest_material_preserves_existing_digest_and_pins() {
    let a = fixture("calculate_tax/1/site/0");
    let b = fixture("calculate_tax/1/site/1");
    let pins = capture_site_snapshot(&a).unwrap();
    let other = capture_site_snapshot(&b).unwrap();
    let report = manifest_report(&a).unwrap();
    assert_eq!(pins.manifest_sha256, hex_sha256(&pins.manifest_bytes));
    assert_eq!(report["static_manifest_sha256"].as_str(), Some(pins.manifest_sha256.as_str()));
    assert_eq!(pins.facts_sha256, capture_fact_digest(&a).unwrap());
    assert_eq!(pins.config_sha256, hex_sha256(b"config"));
    assert_eq!(pins.manifest_bytes, other.manifest_bytes);
    assert_ne!(pins.facts_sha256, other.facts_sha256);
    assert!(site_membership(&a, &pins.manifest_sha256, &pins.facts_sha256, &pins.config_sha256,
        "src/pay.atto", "calculate_tax/1/site/0").unwrap());
    assert!(site_membership(&b, &pins.manifest_sha256, &pins.facts_sha256, &pins.config_sha256,
        "src/pay.atto", "calculate_tax/1/site/0").is_err());
    assert!(capture_site_snapshot(&Store::open_memory().unwrap()).is_err());
}

#[test]
fn site_pins_bind_sites_and_sources_to_one_snapshot() {
    let (a, b) = (fixture("calculate_tax/1/site/0"), fixture("calculate_tax/1/site/1"));
    let pins = capture_site_snapshot(&a).unwrap();
    let report = site_pins(&a, &["src/pay.atto"]).unwrap();
    assert_eq!(report["schema"], "atto-index-site-pins-v1");
    assert_eq!((report["manifest_sha256"].as_str(), report["facts_sha256"].as_str(), report["config_sha256"].as_str()),
        (Some(pins.manifest_sha256.as_str()), Some(pins.facts_sha256.as_str()), Some(pins.config_sha256.as_str())));
    let unit = &report["units"]["src/pay.atto"];
    assert_eq!(unit["source_sha256"], hex_sha256(include_bytes!("fixtures/src/pay.atto")));
    // The listed sites are exactly the members.
    let sites = |report: &serde_json::Value| report["units"]["src/pay.atto"]["sites"].as_array().unwrap().iter()
        .map(|s| s.as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert!(sites(&report).contains(&"src/pay.atto::calculate_tax/1/site/0".into()));
    for site in sites(&report) {
        let (path, local) = site.split_once("::").unwrap();
        assert!(site_membership(&a, &pins.manifest_sha256, &pins.facts_sha256, &pins.config_sha256, path, local).unwrap());
    }
    let other = site_pins(&b, &["src/pay.atto"]).unwrap();
    assert!(other["facts_sha256"] != report["facts_sha256"] && sites(&other) != sites(&report));
    for units in [&[][..], &["src/other.atto"], &["../pay.atto"], &["src/pay.atto", "src/other.atto"]] {
        assert!(site_pins(&a, units).is_err(), "{units:?}");
    }
}
