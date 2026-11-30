//! Regression: generated index state is ignored, intentional inputs are not.
use std::path::Path;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn git(root: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .output()
        .expect("git must be installed")
}

struct Temp(std::path::PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn generated_index_is_ignored_without_hiding_inputs() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Temp(std::env::temp_dir().join(format!(
        "atto-index-git-policy-{}-{nonce}",
        std::process::id()
    )));
    std::fs::create_dir(&root.0).unwrap();
    assert!(git(&root.0, &["init", "-q"]).status.success());
    std::fs::write(&root.0.join(".gitignore"), include_str!("../.gitignore")).unwrap();
    let ignored = [
        ".atto/index/static.sqlite",
        ".atto/index/static.sqlite-wal",
        ".atto/index/static.sqlite-shm",
        ".atto/index/facts/a.jsonl",
        ".atto/index/cache/x",
        ".atto/index/manifest.json",
        "target/debug/a",
    ];
    let visible = [
        "tests/fixtures/example.sqlite",
        "tests/fixtures/example.jsonl",
        "schema.sql",
        "migrations/001.sql",
        "atto-index.toml",
        ".atto/config.toml",
        "nested/.atto/index/static.sqlite",
        "src/index.sqlite",
    ];
    for (paths, expected) in [(&ignored[..], 0), (&visible[..], 1)] {
        for path in paths {
            let file = root.0.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"fixture").unwrap();
            let result = git(&root.0, &["check-ignore", "-q", "--", path]);
            assert_eq!(result.status.code(), Some(expected), "{path}");
        }
    }
    assert!(git(&root.0, &["add", "--", ".gitignore"]).status.success());
    for path in visible {
        assert!(git(&root.0, &["add", "--", path]).status.success());
    }
    assert!(git(&root.0, &["diff", "--quiet"]).status.success());
    let result = git(&root.0, &["ls-files", "--others", "--exclude-standard"]);
    assert!(result.status.success());
    assert!(result.stdout.is_empty());
}
