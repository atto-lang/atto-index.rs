//! Concrete scan/content hash regression, not semantic index or compiler proof.
use atto_index::update::{hex_sha256, scan};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn snapshot(root: &Path) -> Vec<(String, String)> {
    scan(root)
        .unwrap()
        .into_iter()
        .map(|file| {
            let hash = hex_sha256(&fs::read(file.abs).unwrap());
            (file.rel, hash)
        })
        .collect()
}
#[test]
fn same_size_edit_rename_and_delete_are_observable() {
    let root = Scratch(std::env::temp_dir().join(format!("atto-migration-{}-{}",
        std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos())));
    fs::create_dir(&root.0).unwrap();
    fs::write(root.0.join("z.atto"), "fnc a(): int { return 1; }").unwrap();
    fs::write(root.0.join("a.atto"), "fnc b(): int { return 2; }").unwrap();
    fs::create_dir(root.0.join("target")).unwrap();
    fs::write(root.0.join("target/ignored.atto"), "ignored").unwrap();
    let initial = snapshot(&root.0);
    assert_eq!(
        initial.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        ["a.atto", "z.atto"]
    );
    assert_eq!(snapshot(&root.0), initial);
    fs::write(root.0.join("z.atto"), "fnc a(): int { return 3; }").unwrap();
    let edited = snapshot(&root.0);
    assert_eq!(edited[0], initial[0]);
    assert_ne!(edited[1].1, initial[1].1);
    fs::rename(root.0.join("z.atto"), root.0.join("b.atto")).unwrap();
    let renamed = snapshot(&root.0);
    assert_eq!(renamed[1].0, "b.atto");
    assert_eq!(renamed[1].1, edited[1].1);
    fs::remove_file(root.0.join("a.atto")).unwrap();
    assert_eq!(snapshot(&root.0), vec![renamed[1].clone()]);
}
