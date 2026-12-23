#![cfg(unix)]
use atto_index::{
    store::Store,
    update::{update, UpdateOptions},
};
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn operational_sidecar_cannot_replace_committed_generation() {
    let root = Temp(std::env::temp_dir().join(format!(
        "atto-refresh-exit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir(&root.0).unwrap();
    let compiler = root.0.join("fixture-compiler");
    std::fs::write(&compiler, include_bytes!("fixtures/refresh_transport.py")).unwrap();
    std::fs::set_permissions(&compiler, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = root.0.join("main.atto");
    std::fs::write(&source, "fnc main(): int { return 42; }").unwrap();
    let opts = UpdateOptions {
        root: root.0.clone(),
        attoc: compiler,
        jobs: 1,
        force: false,
        compiler_git_sha: None,
    };
    let mut store = Store::open_memory().unwrap();
    update(&mut store, &opts).unwrap();
    let baseline = store.generation().unwrap();
    let snapshot = |s: &Store| {
        s.conn
            .query_row(
                "SELECT sha256,outcome FROM units WHERE path='main.atto'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .unwrap()
    };
    let previous = snapshot(&store);
    for marker in ["FAIL_OPERATION", "FAIL_KILLED"] {
        std::fs::write(&source, marker).unwrap();
        assert!(update(&mut store, &opts).is_err());
        assert_eq!(store.generation().unwrap(), baseline);
        assert_eq!(snapshot(&store), previous);
    }
    std::fs::write(&source, "REJECT").unwrap();
    update(&mut store, &opts).unwrap();
    assert_eq!(store.generation().unwrap(), baseline + 1);
    assert_eq!(snapshot(&store).1, "rejected");
}
