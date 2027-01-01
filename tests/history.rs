//! H0 change history on synthetic repositories built inside each test.
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use atto_index::history::{self, HistoryStore, UpdateOptions};
use serde_json::{json, Value};

static NEXT: AtomicU64 = AtomicU64::new(0);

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
            "atto-index-hist-{tag}-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let r = Repo {
            root,
            clock: 1_700_000_000,
        };
        r.git(&["init", "-q"]);
        r.git(&["config", "user.name", "t"]);
        r.git(&["config", "user.email", "t@example.invalid"]);
        r.git(&["config", "commit.gpgsign", "false"]);
        r
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_AUTHOR_DATE", format!("@{} +0000", self.clock))
            .env("GIT_COMMITTER_DATE", format!("@{} +0000", self.clock))
            .output()
            .expect("git must be installed");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn commit(&mut self, msg: &str) -> String {
        self.clock += 60;
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--no-verify", "-m", msg]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn db(&self) -> PathBuf {
        history::default_db(&self.root)
    }

    fn update(&self) -> Value {
        history::update(&UpdateOptions::new(&self.root)).unwrap()
    }

    fn store(&self) -> HistoryStore {
        HistoryStore::open_readonly(&self.db()).unwrap()
    }

    fn suspects(&self, loc: &str, radius: i64) -> Value {
        history::suspects_in_repo(&history::SuspectsRequest {
            repo: &self.root,
            db: &self.db(),
            loc,
            radius,
            limit: 20,
            since: None,
        })
        .unwrap()
    }
}

fn lines(range: std::ops::RangeInclusive<u32>) -> String {
    range.map(|i| format!("line {i}\n")).collect()
}

/// (path, line, state, certainty, lost_at_sha) of every anchor of `sha`'s
/// seams with this edge.
fn anchors(store: &HistoryStore, sha: &str, edge: &str) -> Vec<AnchorRow> {
    let mut st = store
        .conn()
        .prepare(
            "SELECT a.path, a.line, a.state, a.certainty, a.lost_at_sha
             FROM anchors a JOIN seams s ON s.id = a.seam_id JOIN hunks h ON h.id = s.hunk_id
             WHERE h.sha = ?1 AND s.edge = ?2 ORDER BY s.id",
        )
        .unwrap();
    st.query_map(rusqlite::params![sha, edge], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

type AnchorRow = (Option<String>, Option<i64>, String, String, Option<String>);

fn suspect<'a>(v: &'a Value, sha: &str) -> Option<&'a Value> {
    v["suspects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["sha"] == sha)
}

#[test]
fn deletion_points_are_recorded_and_carried_then_lost() {
    let mut r = Repo::new("deletion");
    r.write("src/pay.atto", &lines(1..=10));
    let c1 = r.commit("create");
    // Pure deletion of lines 5..=6: no surviving line to blame.
    let mut text = lines(1..=4);
    text.push_str(&lines(7..=10));
    r.write("src/pay.atto", &text);
    let c2 = r.commit("drop guard");
    // Three lines inserted at the top shift everything below by three.
    r.write("src/pay.atto", &format!("a\nb\nc\n{text}"));
    let c3 = r.commit("prepend");

    let report = r.update();
    assert_eq!(report["commits_ingested"], 3, "{report}");
    assert_eq!(report["carry"], "none");
    let store = r.store();
    // c1 created the file: hunk is an add, seams at 0 and 11.
    let kinds: Vec<(String, i64, i64)> = store
        .conn()
        .prepare("SELECT kind, new_start, new_len FROM hunks WHERE sha = ?1")
        .unwrap()
        .query_map([&c1], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(kinds, vec![("add".into(), 1, 10)]);
    // The deletion collapsed onto line 4 of c2; at HEAD that is line 7.
    let seam_line: i64 = store
        .conn()
        .query_row(
            "SELECT s.line FROM seams s JOIN hunks h ON h.id = s.hunk_id WHERE h.sha = ?1 AND s.edge = 'deletion_point'",
            [&c2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(seam_line, 4);
    assert_eq!(
        anchors(&store, &c2, "deletion_point"),
        vec![(
            Some("src/pay.atto".into()),
            Some(7),
            "tracked".into(),
            "EXACT".into(),
            None
        )]
    );
    // c3's insertion at the top: above = 0, below = 4.
    assert_eq!(anchors(&store, &c3, "above")[0].1, Some(0));
    assert_eq!(anchors(&store, &c3, "below")[0].1, Some(4));

    // Both neighbours of the gap see the deletion at distance 0.
    for loc in ["src/pay.atto:7", "src/pay.atto:8"] {
        let v = r.suspects(loc, 0);
        let s = suspect(&v, &c2).unwrap_or_else(|| panic!("{loc}: {v}"));
        let reason = &s["reasons"][0];
        assert_eq!(reason["edge"], "deletion_point");
        assert_eq!(reason["distance"], 0);
        assert_eq!(reason["basis"], "derived");
        assert_eq!(reason["certainty"], "EXACT");
        assert_eq!(s["merge_resolution"], Value::Null);
        assert_eq!(v["stale"], false);
        assert_eq!(v["channels"]["proximity"], "used");
    }
    // The nearest seam ranks first.
    let v = r.suspects("src/pay.atto:7", 5);
    assert_eq!(v["suspects"][0]["sha"], c2, "{v}");
    assert_eq!(v["suspects"][0]["rank"], 1);
    // The file-creating commit still encloses line 9 (its seams are 0 and
    // 12 at HEAD) and is reported as an `inside` reason.
    let v = r.suspects("src/pay.atto:9", 0);
    let s = suspect(&v, &c1).unwrap();
    assert!(s["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["edge"] == "inside" && x["certainty"] == "MAY"));

    // Rewriting the line above the gap loses the anchor.
    let mut lines_now: Vec<String> = format!("a\nb\nc\n{text}")
        .lines()
        .map(str::to_string)
        .collect();
    lines_now[6] = "line 4 changed".into();
    r.write("src/pay.atto", &(lines_now.join("\n") + "\n"));
    let c4 = r.commit("rewrite line above the gap");
    let report = r.update();
    assert_eq!(report["carry"], "single_commit", "{report}");
    assert_eq!(report["commits_ingested"], 1);
    let store = r.store();
    assert_eq!(
        anchors(&store, &c2, "deletion_point"),
        vec![(
            Some("src/pay.atto".into()),
            None,
            "lost".into(),
            "EXACT".into(),
            Some(c4.clone())
        )]
    );
    let v = r.suspects("src/pay.atto:7", 0);
    assert!(suspect(&v, &c2).is_none(), "{v}");
    assert!(v["lost_anchors_in_path"].as_i64().unwrap() >= 1);
    // c4 rewrote line 7 itself: its seams 6 and 8 enclose it.
    assert_eq!(suspect(&v, &c4).unwrap()["reasons"][0]["edge"], "inside");
    let v = r.suspects("src/pay.atto:8", 0);
    assert_eq!(suspect(&v, &c4).unwrap()["reasons"][0]["edge"], "below");

    // Up to date: nothing changes, nothing is re-ingested.
    assert_eq!(r.update()["up_to_date"], true);
}

#[test]
fn anchors_shift_across_a_multi_commit_update_and_follow_renames() {
    let mut r = Repo::new("rename");
    r.write("a.atto", &lines(1..=20));
    r.commit("create");
    let mut l: Vec<String> = lines(1..=20).lines().map(str::to_string).collect();
    l[9] = "line 10 edited".into();
    r.write("a.atto", &(l.join("\n") + "\n"));
    let edit = r.commit("edit line 10");
    r.update();
    assert_eq!(
        anchors(&r.store(), &edit, "above"),
        vec![(
            Some("a.atto".into()),
            Some(9),
            "tracked".into(),
            "EXACT".into(),
            None
        )]
    );

    // Two commits in one update: insert two lines at the top, then rename.
    l.insert(0, "x".into());
    l.insert(0, "y".into());
    r.write("a.atto", &(l.join("\n") + "\n"));
    r.commit("prepend");
    r.git(&["mv", "a.atto", "b.atto"]);
    let mv = r.commit("rename");
    let report = r.update();
    assert_eq!(report["carry"], "span", "{report}");
    assert_eq!(report["commits_ingested"], 2);
    let store = r.store();
    assert_eq!(
        anchors(&store, &edit, "above"),
        vec![(
            Some("b.atto".into()),
            Some(11),
            "shifted_by_rename".into(),
            "MAY".into(),
            None
        )]
    );
    assert_eq!(
        anchors(&store, &edit, "below"),
        vec![(
            Some("b.atto".into()),
            Some(13),
            "shifted_by_rename".into(),
            "MAY".into(),
            None
        )]
    );
    // A pure rename records no hunks.
    let n: i64 = store
        .conn()
        .query_row("SELECT count(*) FROM hunks WHERE sha = ?1", [&mv], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n, 0);
    let v = r.suspects("b.atto:12", 1);
    let s = suspect(&v, &edit).unwrap();
    let seam = s["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["edge"] == "above" || x["edge"] == "below")
        .unwrap();
    assert_eq!(seam["anchor_state"], "shifted_by_rename");
    assert_eq!(seam["certainty"], "MAY");
    // The commit that wrote the line is the first suspect.
    assert_eq!(v["suspects"][0]["sha"], edit, "{v}");

    // A rename inside one ingest batch is followed commit by commit too.
    r.git(&["mv", "b.atto", "c.atto"]);
    r.commit("rename again");
    let mut l2 = l.clone();
    l2[0] = "y edited".into();
    r.write("c.atto", &(l2.join("\n") + "\n"));
    r.commit("edit top");
    std::fs::remove_file(r.db()).unwrap();
    let report = r.update();
    assert_eq!(report["carry"], "none");
    assert_eq!(
        anchors(&r.store(), &edit, "above"),
        vec![(
            Some("c.atto".into()),
            Some(11),
            "shifted_by_rename".into(),
            "MAY".into(),
            None
        )]
    );
    // The seams view lists what is anchored in a range.
    let v = history::seams_in_repo(&r.root, &r.db(), "c.atto:11-13", 50).unwrap();
    let shas: Vec<&str> = v["seams"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["sha"].as_str().unwrap())
        .collect();
    assert_eq!(shas, vec![edit.as_str(), edit.as_str()], "{v}");
    assert_eq!(v["seams"][0]["edge"], "above");
    assert_eq!(v["seams"][1]["edge"], "below");
}

#[test]
fn whitespace_only_and_generated_hunks_rank_down() {
    let mut r = Repo::new("flags");
    r.write(".gitattributes", "gen/** linguist-generated\n");
    r.write("src/m.atto", &lines(1..=12));
    r.write("gen/out.atto", &lines(1..=4));
    r.write("vendor.lock", "a\n");
    r.commit("create");
    // Line 4 reindented (whitespace only); line 8 really changed.
    let mut l: Vec<String> = lines(1..=12).lines().map(str::to_string).collect();
    l[3] = "    line   4".into();
    r.write("src/m.atto", &(l.join("\n") + "\n"));
    let ws = r.commit("reindent");
    l[7] = "line 8 changed".into();
    r.write("src/m.atto", &(l.join("\n") + "\n"));
    let real = r.commit("change");
    r.write("gen/out.atto", "regenerated\n");
    r.write("vendor.lock", "b\n");
    let gen = r.commit("regenerate");

    let report = history::update(&UpdateOptions {
        generated: vec!["*.lock".into()],
        ..UpdateOptions::new(&r.root)
    })
    .unwrap();
    assert_eq!(report["commits_ingested"], 4, "{report}");
    let store = r.store();
    let flags = |sha: &str| -> Vec<(Option<String>, i64, i64)> {
        store
            .conn()
            .prepare(
                "SELECT new_path, whitespace_only, generated FROM hunks WHERE sha = ?1 ORDER BY id",
            )
            .unwrap()
            .query_map([sha], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(flags(&ws), vec![(Some("src/m.atto".into()), 1, 0)]);
    assert_eq!(flags(&real), vec![(Some("src/m.atto".into()), 0, 0)]);
    assert_eq!(
        flags(&gen),
        vec![
            (Some("gen/out.atto".into()), 0, 1),
            (Some("vendor.lock".into()), 0, 1)
        ]
    );
    // Line 6 is 1 below the whitespace hunk's below seam (5) ... and the real
    // hunk's above seam (7) is also at distance 1: the real change wins, and
    // only the commit that wrote the line itself is ahead of it.
    let v = r.suspects("src/m.atto:6", 1);
    let w = suspect(&v, &ws).unwrap();
    let real = suspect(&v, &real).unwrap();
    assert!(w["score"].as_i64().unwrap() < real["score"].as_i64().unwrap(), "{v}");
    assert_eq!(real["rank"], 2, "{v}");
    assert_eq!(w["ranks"]["nearest"], Value::Null, "{v}");
    assert_eq!(w["score_terms"]["whitespace_only"], -100);
    assert_eq!(w["reasons"][0]["hunk"]["whitespace_only"], true);
}

#[test]
fn whole_file_deletion_since_filter_and_append_only_store() {
    let mut r = Repo::new("since");
    r.write("keep.atto", &lines(1..=5));
    r.write("gone.atto", &lines(1..=3));
    let c1 = r.commit("create");
    std::fs::remove_file(r.root.join("gone.atto")).unwrap();
    let del = r.commit("delete file");
    r.write("keep.atto", &(lines(1..=5) + "line 6\n"));
    let c3 = r.commit("append");
    r.update();
    let store = r.store();
    // A whole-file deletion has no surviving neighbours: lost at once.
    assert_eq!(
        anchors(&store, &del, "deletion_point"),
        vec![(
            Some("gone.atto".into()),
            None,
            "lost".into(),
            "EXACT".into(),
            Some(del.clone())
        )]
    );
    // The store is append-only for commits, hunks and seams.
    drop(store);
    let rw = rusqlite::Connection::open(r.db()).unwrap();
    for sql in [
        "DELETE FROM commits",
        "UPDATE hunks SET kind = 'add'",
        "DELETE FROM seams",
    ] {
        let e = rw.execute(sql, []).unwrap_err().to_string();
        assert!(e.contains("append-only"), "{sql}: {e}");
    }
    drop(rw);

    let all = r.suspects("keep.atto:5", 2);
    assert!(
        suspect(&all, &c1).is_some() && suspect(&all, &c3).is_some(),
        "{all}"
    );
    let since = history::suspects_in_repo(&history::SuspectsRequest {
        repo: &r.root,
        db: &r.db(),
        loc: "keep.atto:5",
        radius: 2,
        limit: 20,
        since: Some(&del),
    })
    .unwrap();
    assert!(suspect(&since, &c1).is_none(), "{since}");
    assert!(suspect(&since, &c3).is_some());
    assert_eq!(since["since"], json!(del));
    // Invalid refs never reach git.
    assert!(history::suspects_in_repo(&history::SuspectsRequest {
        repo: &r.root,
        db: &r.db(),
        loc: "keep.atto:5",
        radius: 2,
        limit: 20,
        since: Some("--output=/tmp/x"),
    })
    .is_err());
    assert!(history::update(&UpdateOptions {
        rev: "HEAD;rm".into(),
        ..UpdateOptions::new(&r.root)
    })
    .is_err());
    // HEAD moved since the index: reported as stale.
    r.write("keep.atto", &lines(1..=7));
    r.commit("more");
    let v = r.suspects("keep.atto:5", 2);
    assert_eq!(v["stale"], true);
}

#[test]
fn repository_configured_diff_programs_never_run() {
    let mut r = Repo::new("hostile");
    let marker = r.root.join("ran");
    let m = marker.to_str().unwrap();
    r.write(".gitattributes", "*.atto diff=evil\n");
    r.write("x.atto", "a\nb\n");
    r.commit("one");
    r.write("x.atto", "a\nc\n");
    let two = r.commit("two");
    // Repository-local configuration that would run programs on diff.
    r.git(&["config", "diff.evil.textconv", &format!("touch {m}; cat")]);
    r.git(&["config", "diff.evil.command", &format!("touch {m}")]);
    r.git(&["config", "diff.external", &format!("touch {m}")]);
    r.git(&["config", "core.fsmonitor", &format!("touch {m}")]);
    r.git(&["config", "core.hooksPath", r.root.to_str().unwrap()]);
    r.write("post-checkout", &format!("#!/bin/sh\ntouch {m}\n"));
    let report = r.update();
    assert_eq!(report["commits_ingested"], 2, "{report}");
    assert!(!marker.exists(), "a repository-configured program ran");
    let v = r.suspects("x.atto:2", 1);
    assert!(suspect(&v, &two).is_some(), "{v}");
}

fn cli(args: &[&str]) -> (bool, Value, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_atto-index"))
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout).to_string();
    (
        o.status.success(),
        serde_json::from_str(&stdout).unwrap_or(Value::Null),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

fn ask(stdin: &mut std::process::ChildStdin, out: &mut BufReader<std::process::ChildStdout>, m: Value) -> Value {
    writeln!(stdin, "{m}").unwrap();
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn cli_and_gated_mcp_tools() {
    let mut r = Repo::new("cli");
    r.write("p.atto", &lines(1..=6));
    r.commit("create");
    r.write("p.atto", &(lines(1..=2) + &lines(4..=6)));
    let del = r.commit("delete line 3");
    let root = r.root.to_str().unwrap().to_string();

    let (ok, v, e) = cli(&["hist", "update", "--repo", &root]);
    assert!(ok, "{e}");
    assert_eq!(v["commits_ingested"], 2);
    let (ok, v, e) = cli(&[
        "hist", "suspects", "p.atto:3", "--radius", "0", "--repo", &root,
    ]);
    assert!(ok, "{e}");
    assert_eq!(v["suspects"][0]["sha"], del, "{v}");
    assert_eq!(v["suspects"][0]["reasons"][0]["edge"], "deletion_point");
    let (ok, v, e) = cli(&["hist", "seams", "p.atto:2-2", "--repo", &root]);
    assert!(ok, "{e}");
    assert_eq!(v["seams"][0]["edge"], "deletion_point");
    for bad in [
        vec![
            "hist", "suspects", "p.atto:3", "--radius", "-1", "--repo", &root,
        ],
        vec![
            "hist", "suspects", "p.atto:3", "--limit", "0", "--repo", &root,
        ],
        vec![
            "hist", "suspects", "p.atto:3", "--bogus", "1", "--repo", &root,
        ],
        vec!["hist", "suspects", "p.atto", "--repo", &root],
        vec!["hist", "update", "--rev", "--all", "--repo", &root],
        vec!["hist", "update", "--repo", &root, "--repo", &root],
        vec!["hist", "seams", "../p.atto", "--repo", &root],
        vec!["hist", "nope"],
    ] {
        assert!(!cli(&bad).0, "{bad:?} must fail");
    }

    // MCP: history tools exist only with --allow-pr and a root.
    let db = r.root.join("static.sqlite");
    atto_index::store::Store::open(&db).unwrap();
    for allow in [false, true] {
        let mut args = vec![
            "serve",
            "--mcp",
            "--db",
            db.to_str().unwrap(),
            "--root",
            &root,
        ];
        if allow {
            args.push("--allow-pr");
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_atto-index"))
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        ask(&mut stdin, &mut out, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}));
        writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).unwrap();
        let tools = ask(&mut stdin, &mut out, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.contains(&"atto_index_hist_suspects"), allow);
        assert_eq!(names.contains(&"atto_index_hist_seams"), allow);
        assert_eq!(names.contains(&"atto_index_hist_resolutions"), allow);
        assert_eq!(names.contains(&"atto_index_hist_fn"), allow);
        let call = ask(&mut stdin, &mut out, json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
            "name":"atto_index_hist_suspects","arguments":{"loc":"p.atto:3","radius":0}}}),
        );
        let result = &call["result"];
        if allow {
            assert_eq!(result["isError"], false, "{call}");
            assert_eq!(result["structuredContent"]["suspects"][0]["sha"], del);
        } else {
            assert_eq!(result["isError"], true, "{call}");
            assert!(result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("--allow-pr"));
        }
        drop(stdin);
        child.wait().unwrap();
    }
}
