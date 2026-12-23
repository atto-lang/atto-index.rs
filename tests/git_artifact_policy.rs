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
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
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
    std::fs::write(root.0.join(".gitignore"), include_str!("../.gitignore")).unwrap();
    let ignored = [
        ".atto/index/static.sqlite",
        ".atto/index/static.sqlite-wal",
        ".atto/index/static.sqlite-shm",
        ".atto/index/runtime.sqlite",
        ".atto/index/runtime.sqlite-wal",
        ".atto/index/runtime.sqlite-shm",
        ".atto/index/proofs.sqlite",
        ".atto/index/proofs.sqlite-wal",
        ".atto/index/proofs.sqlite-shm",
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
        ".atto/index-config.toml",
        ".atto/indexed/manifest.json",
        "nested/target/fixture.txt",
        "targeted/fixture.txt",
        "tests/fixtures/example.sqlite-wal",
        "tests/fixtures/example.sqlite-shm",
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
    let commit = git(
        &root.0,
        &[
            "-c",
            "user.name=Index Policy Test",
            "-c",
            "user.email=index-test@example.invalid",
            "commit",
            "-qm",
            "baseline",
        ],
    );
    assert!(commit.status.success(), "{:?}", commit.stderr);
    let status = || {
        let output = git(&root.0, &["status", "--porcelain", "--untracked-files=all"]);
        assert!(output.status.success());
        assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    };
    status();

    // Replace placeholder artifacts with actual live SQLite WAL state.
    let cache = root.0.join(".atto/index");
    for name in ["static.sqlite", "static.sqlite-wal", "static.sqlite-shm"] {
        std::fs::remove_file(cache.join(name)).unwrap();
    }
    let connection = rusqlite::Connection::open(cache.join("static.sqlite")).unwrap();
    let mode: String = connection
        .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    connection
        .execute_batch("CREATE TABLE facts(id INTEGER PRIMARY KEY); INSERT INTO facts VALUES(1);")
        .unwrap();
    for name in ["static.sqlite", "static.sqlite-wal", "static.sqlite-shm"] {
        assert!(cache.join(name).is_file(), "{name}");
    }
    status();
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    // A linked worktree has its own local cache, even at the same commit.
    let linked = Temp(root.0.with_extension("linked"));
    let output = git(
        &root.0,
        &[
            "worktree",
            "add",
            "--detach",
            linked.0.to_str().unwrap(),
            "HEAD",
        ],
    );
    assert!(output.status.success(), "{:?}", output.stderr);
    let other_cache = linked.0.join(".atto/index");
    std::fs::create_dir_all(&other_cache).unwrap();
    let other = rusqlite::Connection::open(other_cache.join("static.sqlite")).unwrap();
    let other_mode: String = other
        .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(other_mode, "wal");
    other
        .execute_batch("CREATE TABLE facts(id INTEGER PRIMARY KEY); INSERT INTO facts VALUES(2);")
        .unwrap();
    for (db, expected) in [(&connection, 1_i64), (&other, 2_i64)] {
        let id: i64 = db
            .query_row("SELECT id FROM facts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(id, expected);
        let check: String = db
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(check, "ok");
    }
    let linked_status = || {
        let output = git(
            &linked.0,
            &["status", "--porcelain", "--untracked-files=all"],
        );
        assert!(output.status.success());
        assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    };
    status();
    linked_status();
    drop(other);
    drop(connection);
    status();
    linked_status();
    let output = git(
        &root.0,
        &["worktree", "remove", "--force", linked.0.to_str().unwrap()],
    );
    assert!(output.status.success(), "{:?}", output.stderr);
    status();
}
