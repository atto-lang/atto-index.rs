use atto_index::{facts::validate_unit_path, update::scan};
#[test]
fn canonical_unit_paths_do_not_alias() {
    for p in ["src/main.atto", "unicode/日本語.atto", "file name.atto"] {
        assert!(validate_unit_path(p).is_ok(), "{p}");
    }
    for p in [
        "",
        "/a.atto",
        "a//b.atto",
        "./a.atto",
        "a/../b.atto",
        "a\\b.atto",
        "C:/a.atto",
        "a::b.atto",
        "a\n.atto",
        "a.atto/",
    ] {
        assert!(validate_unit_path(p).is_err(), "{p:?}");
    }
}
#[cfg(unix)]
#[test]
fn reject_real_backslash_filename_instead_of_aliasing_normal_directory() {
    let dir = std::env::temp_dir().join(format!("atto-index-path-alias-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::create_dir(dir.join("a")).unwrap();
    std::fs::write(dir.join("a/b.atto"), "first").unwrap();
    assert_eq!(scan(&dir).unwrap()[0].rel, "a/b.atto");
    std::fs::write(dir.join("a\\b.atto"), "second").unwrap();
    let result = scan(&dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(result.is_err());
}

#[test]
fn direct_ingest_cannot_bypass_canonical_source_identity() {
    let mut s = atto_index::store::Store::open_memory().unwrap();
    let mut u = atto_index::facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
    u.path = "../escape.atto".into();
    assert!(atto_index::ingest::replace_unit(&mut s, &u, None, 0, 0).is_err());
    assert_eq!(s.generation().unwrap(), 0);
    u.path = "src/pay.atto".into();
    u.sha256 = "not-a-digest".into();
    assert!(atto_index::ingest::replace_unit(&mut s, &u, None, 0, 0).is_err());
    assert_eq!(s.generation().unwrap(), 0);
}
