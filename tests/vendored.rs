use std::sync::atomic::{AtomicUsize, Ordering};

use atto_index::store::Store;
use atto_index::update::hex_sha256;
use atto_index::vendored;
use serde_json::json;

static N: AtomicUsize = AtomicUsize::new(0);

fn workspace() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("atto-index-vendored-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("vendor/atto-stdlib")).unwrap();
    std::fs::create_dir_all(d.join("library/core")).unwrap();
    d
}

#[test]
fn reports_pinned_drifted_and_missing_copies() {
    let root = workspace();
    let cmp = b"pub fnc max(a: int, b: int): int { if a > b { return a; } return b; }\n";
    let ord = b"pub fnc lt(a: int, b: int): bool { return a < b; }\n";
    std::fs::write(root.join("library/core/cmp.atto"), cmp).unwrap();
    std::fs::write(root.join("library/core/ord.atto"), b"// edited locally\n").unwrap();
    let lock = json!({"version": 1, "upstream": {"commit": "c".repeat(40), "tree": "t".repeat(40)}, "units": [
        {"source": "stdlib/core/cmp.atto", "output": "library/core/cmp.atto", "source_sha256": hex_sha256(cmp), "output_sha256": hex_sha256(cmp)},
        {"source": "stdlib/core/ord.atto", "output": "library/core/ord.atto", "source_sha256": hex_sha256(ord), "output_sha256": hex_sha256(ord)},
        {"source": "stdlib/core/gone.atto", "output": "library/core/gone.atto", "source_sha256": "a".repeat(64), "output_sha256": "b".repeat(64),
         "extension": "vendor/atto-stdlib/extensions/core/gone.atto.inc", "extension_sha256": "e".repeat(64)},
    ]});
    std::fs::write(root.join(vendored::LOCK_PATH), lock.to_string()).unwrap();
    let store = Store::open_memory().unwrap();
    let r = vendored::report(&store, &root).unwrap();
    assert_eq!(r["valid"], true, "{r:#}");
    assert_eq!(r["summary"], json!({"units": 3, "drifted": 1, "missing": 1, "stale_index": 0}), "{r:#}");
    let u = r["units"].as_array().unwrap();
    assert_eq!(u[0]["state"], "PINNED");
    assert_eq!(u[0]["whole_file_pin"], true);
    assert_eq!(u[0]["index"], "UNINDEXED");
    assert_eq!(u[0]["canonical"]["path"], "stdlib/core/cmp.atto");
    assert_eq!(u[1]["state"], "DRIFTED");
    assert_eq!(u[2]["state"], "MISSING");
    assert_eq!(u[2]["whole_file_pin"], false);
    assert_eq!(u[2]["extension"]["path"], "vendor/atto-stdlib/extensions/core/gone.atto.inc");
    let c = vendored::canonical_of(&root, "library/core/cmp.atto").unwrap().unwrap();
    assert_eq!(c["commit"], "c".repeat(40));
    assert!(vendored::canonical_of(&root, "src/main.atto").unwrap().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn absent_and_invalid_locks_are_reported_not_fatal() {
    let root = workspace();
    let store = Store::open_memory().unwrap();
    std::fs::remove_dir_all(root.join("vendor")).unwrap();
    assert_eq!(vendored::report(&store, &root).unwrap()["present"], false);
    std::fs::create_dir_all(root.join("vendor/atto-stdlib")).unwrap();
    std::fs::write(root.join(vendored::LOCK_PATH), r#"{"version":1,"units":[{"source":"../../etc/passwd","output":"x","source_sha256":"0","output_sha256":"0"}]}"#).unwrap();
    let r = vendored::report(&store, &root).unwrap();
    assert_eq!(r["valid"], false, "{r:#}");
    assert!(r["errors"].to_string().contains("workspace-relative"), "{r:#}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn declared_variants_module_wrap_and_unknown_keys() {
    let root = workspace();
    let canon = b"pub fnc split(p: str): int { return 0; }\n";
    let local = b"pub fnc split(p: str): int { return 1; }\n";
    std::fs::create_dir_all(root.join("core")).unwrap();
    std::fs::write(root.join("library/core/path.atto"), local).unwrap();
    std::fs::write(root.join("core/identity.atto"), canon).unwrap();
    let lock = json!({"version": 1, "upstream": {"commit": "c".repeat(40)}, "units": [
        {"source": "stdlib/std/path.atto", "output": "library/core/path.atto", "source_sha256": hex_sha256(canon), "output_sha256": hex_sha256(local),
         "variant_reason": "backend keeps empty components"},
        {"source": "stdlib/core/identity.atto", "output": "core/identity.atto", "source_sha256": hex_sha256(canon), "output_sha256": hex_sha256(canon),
         "module_wrap": true, "future_field": 1},
    ]});
    std::fs::write(root.join(vendored::LOCK_PATH), lock.to_string()).unwrap();
    let r = vendored::report(&Store::open_memory().unwrap(), &root).unwrap();
    assert_eq!(r["summary"]["drifted"], 0, "{r:#}");
    let u = r["units"].as_array().unwrap();
    assert_eq!((u[0]["state"].as_str(), u[0]["kind"].as_str(), u[0]["whole_file_pin"].as_bool()), (Some("VARIANT"), Some("variant"), Some(false)));
    assert_eq!(u[0]["variant_reason"], "backend keeps empty components");
    assert_eq!((u[1]["state"].as_str(), u[1]["kind"].as_str(), u[1]["whole_file_pin"].as_bool()), (Some("PINNED"), Some("module_wrap"), Some(false)));
    assert_eq!(u[1]["module_wrap"], true);
    assert_eq!(u[1]["unknown_keys"], json!(["future_field"]));
    // A variant whose bytes changed after pinning is still DRIFTED.
    std::fs::write(root.join("library/core/path.atto"), b"// edited\n").unwrap();
    let r = vendored::report(&Store::open_memory().unwrap(), &root).unwrap();
    assert_eq!(r["units"][0]["state"], "DRIFTED");
    let _ = std::fs::remove_dir_all(&root);
}
