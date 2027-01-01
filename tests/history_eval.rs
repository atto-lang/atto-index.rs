//! H3: labels, the evaluation harness and co-change, on a synthetic history.
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

struct Repo {
    root: PathBuf,
    clock: u64,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Repo {
    fn new(tag: &str) -> Repo {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "atto-index-h3-{tag}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let r = Repo {
            root,
            clock: 1_700_000_000,
        };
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

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_AUTHOR_DATE", format!("@{} +0000", self.clock))
            .env("GIT_COMMITTER_DATE", format!("@{} +0000", self.clock))
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn commit(&mut self, files: &[(&str, &str)], message: &str) -> String {
        for (p, text) in files {
            std::fs::write(self.root.join(p), text).unwrap();
        }
        self.clock += 60;
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--no-verify", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn hist(&self, args: &[&str]) -> Result<Value, String> {
        let o = Command::new(env!("CARGO_BIN_EXE_atto-index"))
            .arg("hist")
            .args(args)
            .args(["--repo", self.root.to_str().unwrap()])
            .output()
            .unwrap();
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).to_string());
        }
        Ok(serde_json::from_slice(&o.stdout).unwrap())
    }

    /// Written inside `.git`, so it never becomes part of a commit.
    fn labels(&self, v: &Value) -> String {
        let p = self.root.join(".git/labels.json");
        std::fs::write(&p, v.to_string()).unwrap();
        p.to_str().unwrap().to_string()
    }
}

fn text(lines: &[&str]) -> String {
    (1..=20)
        .map(
            |i| match lines.iter().find(|l| l.starts_with(&format!("{i}:"))) {
                Some(l) => format!("{}\n", l.split_once(':').unwrap().1),
                None => format!("line {i}\n"),
            },
        )
        .collect()
}

#[test]
fn labels_from_messages_are_replayed_as_of_the_fix() {
    let mut r = Repo::new("replay");
    r.commit(&[("a.txt", &text(&[])), ("b.txt", "b\n")], "start");
    // The bug arrives through a merged branch, named by its branch commit.
    r.git(&["switch", "-q", "-c", "side"]);
    let bug = r.commit(&[("a.txt", &text(&["10:bug"]))], "add a feature");
    r.git(&["switch", "-q", "main"]);
    r.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "Merge pull request #7 from x/side",
        "side",
    ]);
    let merge = r.git(&["rev-parse", "HEAD"]);
    r.commit(&[("a.txt", &text(&["10:bug", "2:noise"]))], "unrelated");
    let fix = r.commit(
        &[("a.txt", &text(&["10:right", "2:noise"]))],
        &format!(
            "fix: the feature\n\nRegression introduced in\ncommit {}.",
            &bug[..10]
        ),
    );
    let by_pull = r.commit(&[("b.txt", "b2\n")], "fix b\n\nThis was broken by #7.");
    // Later edits of the same line must not be visible to the replay.
    r.commit(&[("a.txt", &text(&["10:later", "2:noise"]))], "rewrite");
    r.git(&["revert", "--no-edit", "HEAD"]);
    let revert = r.git(&["rev-parse", "HEAD"]);

    let found = r.hist(&["labels"]).unwrap();
    let list = found["labels"].as_array().unwrap();
    let brief: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|l| {
            (
                l["fix"].as_str().unwrap(),
                l["source"].as_str().unwrap(),
                l["causes"][0].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(brief[0].0, revert);
    assert_eq!(brief[0].1, "revert");
    assert_eq!(
        brief[1..],
        [
            (by_pull.as_str(), "stated", merge.as_str()),
            (fix.as_str(), "stated", bug.as_str()),
        ]
    );

    let file = r.labels(&found);
    let v = r.hist(&["eval", &file, "--jobs", "2"]).unwrap();
    assert_eq!(v["replayed"], 3, "{v}");
    let of = |sha: &str| {
        let all = v["fixes"].as_array().unwrap();
        all.iter().find(|f| f["fix"] == sha).unwrap().clone()
    };
    let f = of(&fix);
    assert_eq!(f["asked_at"], r.git(&["rev-parse", &format!("{fix}^")]));
    // A branch commit is found as the merge that landed it.
    assert_eq!(f["introduced_by"], json!([merge]));
    assert_eq!(f["places"].as_array().unwrap().len(), 1);
    assert_eq!(f["places"][0]["line"], 10);
    for m in ["suspects", "blame_line", "blame_nearest"] {
        assert_eq!(f["places"][0][m], 1, "{m}: {f}");
    }
    assert_eq!(f["places"][0]["file_recent"], 2, "{f}");
    // #7 never touched b.txt: nobody can find it, and that is counted.
    let b = of(&by_pull);
    assert_eq!(b["places"][0]["suspects"], Value::Null);
    let stated = &v["results"]["stated"];
    assert_eq!(stated["fixes"], 2);
    assert_eq!(stated["cause_never_touched_file"], 0.5);
    assert_eq!(stated["methods"]["suspects"]["top1"], 0.5);
    assert_eq!(
        stated["methods"]["blame_line"]["suspects_minus_this_top1"]["mean"],
        0.0
    );
    assert_eq!(v["results"]["revert"]["fixes"], 1);
    // The same input gives the same output.
    assert_eq!(r.hist(&["eval", &file, "--jobs", "1"]).unwrap(), v);

    // A window too short to hold the cause is a miss, and says so.
    let only = r.labels(&json!({"labels": [{"fix": fix, "causes": [bug]}]}));
    let v = r.hist(&["eval", &only, "--max-commits", "1"]).unwrap();
    assert_eq!(v["fixes"][0]["outside_window"], true);
    assert_eq!(v["fixes"][0]["places"][0]["suspects"], Value::Null);
    assert_eq!(v["fixes"][0]["places"][0]["blame_line"], 1);
}

#[test]
fn unusable_labels_are_reported_and_bad_input_is_refused() {
    let mut r = Repo::new("bad");
    let first = r.commit(&[("a.txt", "a\n")], "start");
    let added = r.commit(&[("new.txt", "n\n")], "add a file");
    let fix = r.commit(&[("a.txt", "b\n")], "fix");
    let later = r.commit(&[("a.txt", "c\n")], "later");
    let missing = "1".repeat(40);
    let file = r.labels(&json!({"labels": [
        {"fix": fix, "causes": [first]},
        {"fix": first, "causes": [first]},
        {"fix": added, "causes": [first]},
        {"fix": later, "causes": [missing]},
        {"fix": missing, "causes": [first]},
    ]}));
    let v = r.hist(&["eval", &file]).unwrap();
    assert_eq!(v["replayed"], 1);
    let reasons: Vec<&str> = v["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["reason"].as_str().unwrap())
        .collect();
    assert_eq!(
        reasons,
        [
            "fix has no parent",
            "fix changes no existing lines",
            "cause is not in the repository",
            "fix is not in the repository"
        ]
    );
    let file = r.labels(&json!({"labels": [{"fix": fix, "causes": [later]}]}));
    let e = r.hist(&["eval", &file]).unwrap_err();
    assert!(e.contains("no label could be replayed"), "{e}");

    for (bad, why) in [
        (json!({"labels": []}), "at least one label"),
        (
            json!({"labels": [{"fix": "HEAD", "causes": [first]}]}),
            "full commit ids",
        ),
        (json!({"labels": [{"fix": fix, "causes": []}]}), "no causes"),
        (
            json!({"labels": [{"fix": fix, "causes": [first]}, {"fix": fix, "causes": [first]}]}),
            "labelled twice",
        ),
    ] {
        let e = r.hist(&["eval", &r.labels(&bad)]).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
    let file = r.labels(&json!({"labels": [{"fix": fix, "causes": [first]}]}));
    for args in [
        &["eval"][..],
        &["eval", &file, "--jobs", "0"],
        &["eval", &file, "--max-queries", "0"],
        &["eval", &file, "--max-commits", "0"],
        &["labels", "--max-commits", "0"],
        &["labels", "extra"],
        &["cochange"],
    ] {
        assert!(r.hist(args).is_err(), "{args:?}");
    }
}

#[test]
fn cochange_counts_pairs_and_ignores_sweeping_commits() {
    let mut r = Repo::new("cochange");
    r.commit(
        &[("a.txt", "0\n"), ("b.txt", "0\n"), ("c.txt", "0\n")],
        "start",
    );
    for i in 1..=3 {
        let t = format!("{i}\n");
        r.commit(&[("a.txt", &t), ("b.txt", &t)], "pair");
    }
    r.commit(&[("a.txt", "x\n")], "a alone");
    r.commit(&[("c.txt", "x\n")], "c alone");
    // Layout only: not a change of `c.txt`.
    r.commit(&[("a.txt", "y\n"), ("c.txt", "  x\n")], "reindent c");
    let sweep: Vec<(String, String)> = (0..40)
        .map(|i| (format!("f{i}.txt"), "s\n".into()))
        .chain([
            ("a.txt".into(), "s\n".into()),
            ("c.txt".into(), "s\n".into()),
        ])
        .collect();
    let sweep: Vec<(&str, &str)> = sweep.iter().map(|(a, b)| (&**a, &**b)).collect();
    r.commit(&sweep, "sweep");
    r.hist(&["update"]).unwrap();

    let v = r.hist(&["cochange", "a.txt"]).unwrap();
    assert_eq!(v["commits"], 7, "{v}");
    assert_eq!(v["commits_counted"], 6, "{v}");
    let with = v["changes_with"].as_array().unwrap();
    // `c.txt` came along once, in the first commit, which is a coincidence.
    assert_eq!(with.len(), 1, "{v}");
    assert_eq!(with[0]["with"], "b.txt");
    assert_eq!(with[0]["support"], 4);
    assert_eq!(with[0]["confidence"], 0.667);
    assert_eq!(with[0]["reverse_confidence"], 1.0);
    assert_eq!(with[0]["basis"], "statistical");

    let v = r.hist(&["cochange", "nope.txt"]).unwrap();
    assert_eq!(v["commits"], 0);
    assert_eq!(v["gaps"].as_array().unwrap().len(), 2, "{v}");
    assert!(r.hist(&["cochange", "../a.txt"]).is_err());
    assert!(r.hist(&["cochange", "a.txt", "--limit", "0"]).is_err());
}
