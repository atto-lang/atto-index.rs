//! Merge-resolution records on synthetic repositories built inside each test.
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use atto_index::history::{self, UpdateOptions};
use atto_index::history_merge::{self, ResolutionsQuery};
use serde_json::Value;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(tag: &str) -> Repo {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "atto-index-merge-{tag}-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let r = Repo(root);
        r.git(&["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            r.git(&["config", k, v]);
        }
        r
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_EDITOR", "true")
            .output()
            .expect("git must be installed")
    }

    fn git(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }

    fn commit(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--no-verify", "-m", msg]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `main` and `side` both changed line 5 of f.atto; checked out on main.
    fn diverged(tag: &str) -> Repo {
        let r = Repo::new(tag);
        r.write("f.atto", &file("line 5\n"));
        r.write("other.atto", "one\ntwo\nthree\n");
        r.commit("base");
        r.git(&["checkout", "-q", "-b", "side"]);
        r.write("f.atto", &file("theirs\n"));
        r.write("other.atto", "one\ntwo\nthree\nfour\n");
        r.commit("side");
        r.git(&["checkout", "-q", "main"]);
        r.write("f.atto", &file("ours\n"));
        r.commit("main");
        r
    }

    /// Merge `side` into the current branch, resolving line 5 as given.
    fn merge(&self, resolved: &str) -> String {
        assert!(!self
            .run(&["merge", "-q", "--no-ff", "side"])
            .status
            .success());
        self.write("f.atto", &file(resolved));
        self.commit("merge")
    }

    fn update(&self) -> Value {
        history::update(&UpdateOptions::new(&self.0)).unwrap()
    }

    fn record(&self) -> Result<Value, String> {
        history_merge::record_resolution(&self.0, &history::default_db(&self.0))
    }

    fn resolutions(&self, merge: Option<&str>) -> Value {
        history_merge::resolutions_in_repo(
            &self.0,
            &history::default_db(&self.0),
            &ResolutionsQuery {
                merge,
                path: None,
                outcome: None,
                limit: 50,
            },
        )
        .unwrap()
    }

    fn suspects(&self, loc: &str, radius: i64) -> Value {
        history::suspects_in_repo(&history::SuspectsRequest {
            repo: &self.0,
            db: &history::default_db(&self.0),
            loc,
            radius,
            limit: 20,
            since: None,
        })
        .unwrap()
    }
}

fn file(middle: &str) -> String {
    let l = |r: std::ops::RangeInclusive<u32>| r.map(|i| format!("line {i}\n")).collect::<String>();
    l(1..=4) + middle + &l(6..=10)
}

#[test]
fn reconstructs_every_outcome() {
    for (resolved, want, len) in [
        ("ours\n", "ours", 1),
        ("theirs\n", "theirs", 1),
        ("ours\ntheirs\n", "both", 2),
        ("theirs\nours\n", "both", 2),
        ("line 5\n", "base", 1),
        ("", "dropped", 0),
        ("something new\nhere\n", "rewritten", 2),
    ] {
        let r = Repo::diverged("outcome");
        let sha = r.merge(resolved);
        let report = r.update();
        assert_eq!(report["merges"]["with_conflicts"], 1, "{want}: {report}");
        let v = r.resolutions(Some(&sha));
        let g = &v["resolutions"][0];
        assert_eq!(g["commit"], sha, "{v}");
        assert_eq!(g["fidelity"], "reconstructed");
        assert_eq!(g["regions"].as_array().unwrap().len(), 1, "{want}: {v}");
        let region = &g["regions"][0];
        assert_eq!(region["outcome"], want, "{v}");
        assert_eq!(
            (&region["start"], &region["lines"]),
            (&5.into(), &len.into()),
            "{v}"
        );
        assert_eq!(region["outside_conflict"], false);
        assert_eq!(region["certainty"], "MAY");
    }
}

#[test]
fn clean_merges_are_quiet_and_unexplained_edits_are_not() {
    let r = Repo::diverged("evil");
    // An edit far from the conflict, in a file git merged by itself.
    assert!(!r.run(&["merge", "-q", "side"]).status.success());
    r.write("f.atto", &(file("ours\n").replace("line 10", "sneaky")));
    let sha = r.commit("merge");
    r.update();
    let v = r.resolutions(Some(&sha));
    let regions = v["resolutions"][0]["regions"].as_array().unwrap();
    assert_eq!(regions.len(), 2, "{v}");
    assert_eq!(regions[1]["outcome"], "edited");
    assert_eq!(regions[1]["outside_conflict"], true);
    assert_eq!(regions[1]["start"], 10);
    let s = r.suspects("f.atto:10", 0);
    assert_eq!(s["suspects"][0]["sha"], sha, "{s}");
    assert_eq!(s["suspects"][0]["merge_resolution"][0], "edited", "{s}");

    // A clean merge leaves a row in `merges` and no regions.
    r.git(&["checkout", "-q", "-b", "clean", "HEAD~1"]);
    r.write("new.atto", "x\n");
    r.commit("new file");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--no-ff", "-m", "clean", "clean"]);
    let report = r.update();
    assert_eq!(report["merges"]["analyzed"], 1, "{report}");
    assert_eq!(report["merges"]["clean"], 1, "{report}");
    // Nothing is analyzed twice.
    assert_eq!(r.update()["merges"]["analyzed"], 0);
}

#[test]
fn a_side_discarded_without_a_conflict_is_reported() {
    let r = Repo::diverged("discard");
    r.git(&["merge", "-q", "--no-ff", "-s", "ours", "-m", "ours", "side"]);
    let sha = r.git(&["rev-parse", "HEAD"]);
    r.update();
    let v = r.resolutions(Some(&sha));
    let regions = v["resolutions"][0]["regions"].as_array().unwrap();
    let other = regions.iter().find(|x| x["path"] == "other.atto").unwrap();
    assert_eq!(other["scope"], "file", "{v}");
    assert_eq!(other["outcome"], "ours");
    assert_eq!(other["outside_conflict"], true);
    let s = r.suspects("other.atto:3", 0);
    assert!(
        s["suspects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["sha"] == sha),
        "{s}"
    );
}

#[test]
fn resolutions_on_a_merged_branch_reach_suspects_at_head() {
    let r = Repo::diverged("branch");
    // Conflicts resolved while bringing main into the branch...
    r.git(&["checkout", "-q", "side"]);
    assert!(!r.run(&["merge", "-q", "main"]).status.success());
    r.write("f.atto", &file("combined\n"));
    let resolved = r.commit("merge main into side");
    // ...then a clean merge to main, and lines added above.
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--no-ff", "-m", "land", "side"]);
    r.write("f.atto", &format!("header\nheader\n{}", file("combined\n")));
    r.commit("shift");
    r.update();
    let v = r.suspects("f.atto:7", 0);
    assert_eq!(v["channels"]["resolution"], "used");
    let s = v["suspects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["sha"] == resolved);
    let s = s.unwrap_or_else(|| panic!("{v}"));
    assert_eq!(s["merge_resolution"][0], "rewritten", "{v}");
    assert_eq!(s["reasons"][0]["head_region"]["above"], 6, "{v}");
    // Once that line is rewritten past its neighbours, it is not guessed at.
    r.write("f.atto", "gone\n");
    r.commit("rewrite");
    r.update();
    let v = r.suspects("f.atto:1", 5);
    assert!(
        v["suspects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["sha"] != resolved),
        "{v}"
    );
}

#[test]
fn modify_delete_and_octopus() {
    let r = Repo::diverged("moddel");
    r.git(&["checkout", "-q", "-b", "gone", "main"]);
    r.git(&["rm", "-q", "f.atto"]);
    r.commit("delete f");
    assert!(!r.run(&["merge", "-q", "side"]).status.success());
    r.git(&["rm", "-q", "f.atto"]);
    let sha = r.commit("keep the deletion");
    r.update();
    let v = r.resolutions(Some(&sha));
    let g = &v["resolutions"][0]["regions"][0];
    assert_eq!(
        (&g["scope"], &g["outcome"]),
        (&"file".into(), &"ours".into()),
        "{v}"
    );

    for b in ["o1", "o2"] {
        r.git(&["checkout", "-q", "-b", b, "gone"]);
        r.write(b, "x\n");
        r.commit(b);
    }
    r.git(&["checkout", "-q", "gone"]);
    r.git(&["merge", "-q", "--no-ff", "-m", "octopus", "o1", "o2"]);
    let report = r.update();
    assert_eq!(report["merges"]["unknown"], 1, "{report}");
    assert_eq!(r.update()["merges"]["analyzed"], 0);
}

#[test]
fn captures_a_rebase_and_links_it() {
    let r = Repo::diverged("rebase");
    assert!(r.record().unwrap_err().contains("no merge"));
    r.git(&["checkout", "-q", "side"]);
    assert!(!r.run(&["rebase", "-q", "main"]).status.success());
    assert!(r.record().unwrap_err().contains("markers"));
    r.write("f.atto", &file("mixed\n"));
    // Before `git add`, and again after it: one record.
    let v = r.record().unwrap();
    assert_eq!(v["operation"], "rebase", "{v}");
    assert_eq!(v["outcomes"][0]["outcome"], "rewritten", "{v}");
    r.git(&["add", "f.atto"]);
    r.record().unwrap();
    r.git(&["rebase", "--continue"]);
    let sha = r.git(&["rev-parse", "HEAD"]);
    let report = r.update();
    assert_eq!(report["merges"]["captures_linked"], 1, "{report}");
    let v = r.resolutions(Some(&sha));
    assert_eq!(v["store"]["captures"], 1, "{v}");
    assert_eq!(v["resolutions"][0]["fidelity"], "captured", "{v}");
    assert_eq!(v["resolutions"][0]["commit"], sha);
    let s = r.suspects("f.atto:5", 0);
    assert_eq!(s["suspects"][0]["sha"], sha, "{s}");
    assert_eq!(s["suspects"][0]["merge_resolution"][0], "rewritten", "{s}");
}

#[test]
fn a_captured_merge_agrees_with_its_reconstruction() {
    let r = Repo::diverged("agree");
    assert!(!r.run(&["merge", "-q", "side"]).status.success());
    r.write("f.atto", &file("theirs\n"));
    assert_eq!(r.record().unwrap()["outcomes"][0]["outcome"], "theirs");
    let sha = r.commit("merge");
    r.update();
    let v = r.resolutions(Some(&sha));
    let all = v["resolutions"].as_array().unwrap();
    assert_eq!(all.len(), 2, "{v}");
    for g in all {
        assert_eq!(g["commit"], sha, "{v}");
        assert_eq!(g["regions"][0]["outcome"], "theirs", "{v}");
        assert_eq!(g["regions"][0]["start"], 5, "{v}");
    }
    // Suspects count the merge's resolution once, from the capture.
    let s = r.suspects("f.atto:5", 0);
    let m = s["suspects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["sha"] == sha)
        .unwrap();
    assert_eq!(m["merge_resolution"].as_array().unwrap().len(), 1, "{s}");
}

#[test]
fn merge_drivers_never_run_and_the_repository_gains_no_objects() {
    let r = Repo::diverged("driver");
    r.merge("ours\n");
    let count = || r.git(&["count-objects"]);
    let before = count();
    r.update();
    assert_eq!(count(), before, "reconstruction wrote into the repository");

    let marker = r.0.join("ran");
    r.git(&[
        "config",
        "merge.evil.driver",
        &format!("touch {}", marker.display()),
    ]);
    r.write(".git/info/attributes", "*.atto merge=evil\n");
    std::fs::remove_file(history::default_db(&r.0)).unwrap();
    let report = r.update();
    assert!(
        report["merges"]["skipped"]
            .as_str()
            .unwrap()
            .contains("driver"),
        "{report}"
    );
    assert!(!marker.exists());
}

#[test]
fn a_shallow_clone_is_called_out() {
    let r = Repo::diverged("shallow");
    r.merge("ours\n");
    assert_eq!(r.update()["shallow"], false);
    let c = Repo::new("shallow-clone");
    let url = format!("file://{}", r.0.display());
    c.git(&["fetch", "-q", "--depth=1", &url, "main"]);
    c.git(&["reset", "-q", "--hard", "FETCH_HEAD"]);
    let v = c.update();
    assert_eq!(v["shallow"], true, "{v}");
    assert!(v["warning"].as_str().unwrap().contains("unshallow"));
}

#[test]
fn cli_round_trip_and_bad_input() {
    let r = Repo::diverged("cli");
    let sha = r.merge("new\n");
    let root = r.0.to_str().unwrap();
    let cli = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_atto-index"))
            .args(args)
            .args(["--repo", root])
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).to_string(),
        )
    };
    assert!(cli(&["hist", "update"]).0);
    let (ok, out) = cli(&[
        "hist",
        "resolutions",
        "--outcome",
        "rewritten",
        "--path",
        "f.atto",
    ]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(ok);
    assert_eq!(v["resolutions"][0]["commit"], sha, "{v}");
    assert!(!cli(&["hist", "resolutions", "--outcome", "nonsense"]).0);
    assert!(!cli(&["hist", "resolutions", "--path", "../x"]).0);
    assert!(!cli(&["hist", "resolutions", "extra"]).0);
    assert!(!cli(&["hist", "record-resolution"]).0);
}
