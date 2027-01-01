//! Function-level history (`hist facts`, `hist fn` and the function channels
//! of `hist suspects`) on repositories built inside each test.
//!
//! Most tests use a stand-in compiler that prints the facts a test wrote into
//! its sources as `//@` comments. They check the history, not the Atto
//! language; the last test uses a real `attoc` when ATTOC is set.
#![cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use atto_index::history::{self, UpdateOptions};
use atto_index::history_fn::{self, FactsOptions};
use serde_json::{json, Value};

const COMPILER: &str = r#"#!/bin/sh
here=$(dirname "$0")
while [ $# -gt 0 ]; do
  case "$1" in
    --check) file=$2; shift ;;
    --index) out=$2; shift ;;
    --index-unit) unit=$2; shift ;;
  esac
  shift
done
sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
echo "$unit" >> "$here/log"
grep -q '^//@crash' "$file" && [ ! -e "$here/fixed" ] && exit 3
deps= ; outcome=accepted ; diagnostic=null
for d in $(sed -n 's|^//@dep ||p' "$file"); do
  if [ -f "$d" ]; then s="\"$(sha "$d")\""; else s=null; outcome=rejected; diagnostic='{"code":"E_IMPORT","message":"missing import"}'; fi
  deps="$deps${deps:+,}{\"unit\":\"$d\",\"sha256\":$s}"
done
if grep -q '^//@reject' "$file"; then outcome=rejected; diagnostic='{"code":"E_TEST","message":"not supported"}'; fi
printf '{"kind":"unit","schema":"atto-index-facts-v1","unit":"%s","source_sha256":"%s","compiler":"stand-in","compiler_version":"1","compiler_git_sha":null,"outcome":"%s","diagnostic":%s,"lines":1,"dependencies":[%s]}\n' \
  "$unit" "$(sha "$file")" "$outcome" "$diagnostic" "$deps" > "$out"
[ "$outcome" = rejected ] && exit 1
if [ "$unit" = probe.atto ]; then
  echo '{"kind":"function","id":"main/0","qname":"main","arity":0,"owner":"top","ret":"int","suspends":false,"line":1,"col":1,"end_line":2,"coverage":"full","gaps":[],"rejected":null}' >> "$out"
fi
sed -n 's|^//@ ||p' "$file" >> "$out"
exit 0
"#;

struct Fun {
    name: &'static str,
    params: &'static [&'static str],
    text: String,
    calls: &'static [&'static str],
}

fn fun(
    name: &'static str,
    params: &'static [&'static str],
    body: &str,
    calls: &'static [&'static str],
) -> Fun {
    let args: Vec<String> = params
        .iter()
        .enumerate()
        .map(|(i, t)| format!("{t} p{i}"))
        .collect();
    Fun {
        name,
        params,
        text: format!("pub fnc {name}({}): int {{\n{body}\n}}\n", args.join(", ")),
        calls,
    }
}

/// A source file, its facts in trailing comments. Guards are read from the
/// `if` lines of each body.
fn source(head: &str, deps: &[&str], funs: &[Fun]) -> String {
    let mut out = head.to_string();
    let mut facts = Vec::new();
    for f in funs {
        let line = out.lines().count() as i64 + 1;
        let id = format!("{}/{}", f.name, f.params.len());
        let last = line + f.text.lines().count() as i64 - 2;
        facts.push(json!({"kind":"function","id":id,"qname":f.name,"arity":f.params.len(),"owner":"top",
            "ret":"int","suspends":false,"line":line,"col":9,"end_line":last,"coverage":"full","gaps":[],"rejected":null}));
        for (i, t) in f.params.iter().enumerate() {
            facts.push(json!({"kind":"binding","id":format!("{id}#p{i}@0"),"fn":id,"name":format!("p{i}"),"type":t,
                "mutable":false,"role":"param","param_index":i,"line":line,"col":9}));
        }
        for (i, l) in f
            .text
            .lines()
            .enumerate()
            .filter(|(_, l)| l.trim_start().starts_with("if "))
        {
            facts.push(json!({"kind":"guard","id":format!("{id}/g{i}"),"fn":id,"parent":null,"form":"if","arm":0,
                "line":line + i as i64,"col":3,"text":l.trim().trim_start_matches("if ").trim_end_matches(" {"),"reads":[],"negates":[]}));
        }
        for c in f.calls {
            facts.push(json!({"kind":"call","fn":id,"callee":c,"call_kind":if c.starts_with("builtin:") {"builtin"} else {"call"},
                "certainty":"EXACT","line":line + 1,"col":3,"guard":null,"args":[]}));
        }
        out.push_str(&f.text);
        out.push('\n');
    }
    for d in deps {
        out.push_str(&format!("//@dep {d}\n"));
    }
    for f in facts {
        out.push_str(&format!("//@ {f}\n"));
    }
    out
}

struct Repo {
    dir: PathBuf,
    clock: u64,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Repo {
    fn new() -> Repo {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "atto-index-histfn-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.join("ws")).unwrap();
        let r = Repo {
            dir: dir.canonicalize().unwrap(),
            clock: 1_700_000_000,
        };
        r.install(COMPILER);
        r.git(&["init", "-q"]);
        r.git(&["config", "user.name", "t"]);
        r.git(&["config", "user.email", "t@example.invalid"]);
        r.git(&["config", "commit.gpgsign", "false"]);
        r
    }

    fn install(&self, script: &str) {
        let attoc = self.dir.join("attoc");
        std::fs::write(&attoc, script).unwrap();
        std::fs::set_permissions(&attoc, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn root(&self) -> PathBuf {
        self.dir.join("ws")
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(self.root())
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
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
        let p = self.root().join(path);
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
        history::default_db(&self.root())
    }

    fn options(&self) -> FactsOptions {
        FactsOptions {
            repo: self.root(),
            db: self.db(),
            attoc: self.dir.join("attoc"),
            max_commits: 100,
            jobs: 2,
        }
    }

    fn facts(&self) -> Value {
        history::update(&UpdateOptions::new(&self.root())).unwrap();
        history_fn::backfill(&self.options()).unwrap()
    }

    /// Files the compiler was asked about since the last call.
    fn compiled(&self) -> Vec<String> {
        let log = self.dir.join("log");
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(log);
        let mut v: Vec<String> = text
            .lines()
            .filter(|l| *l != "probe.atto")
            .map(str::to_string)
            .collect();
        v.sort();
        v
    }

    fn of(&self, key: &str) -> Value {
        history_fn::fn_in_repo(&self.root(), &self.db(), key, 50).unwrap()
    }

    fn suspects(&self, loc: &str) -> Value {
        history::suspects_in_repo(&history::SuspectsRequest {
            repo: &self.root(),
            db: &self.db(),
            loc,
            radius: 1,
            limit: 20,
            since: None,
        })
        .unwrap()
    }
}

/// (commit, change, aspects) of each entry, newest first.
fn brief(v: &Value) -> Vec<(String, String, Vec<String>)> {
    v["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["sha"].as_str().unwrap().into(),
                c["change"].as_str().unwrap().into(),
                c["aspects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a.as_str().unwrap().into())
                    .collect(),
            )
        })
        .collect()
}

fn entry(sha: &str, change: &str, aspects: &[&str]) -> (String, String, Vec<String>) {
    (
        sha.into(),
        change.into(),
        aspects.iter().map(|a| a.to_string()).collect(),
    )
}

#[test]
fn each_commit_says_how_a_function_changed_and_leaves_its_neighbours_out() {
    let mut r = Repo::new();
    let other = || fun("other", &[], "  return 1;", &[]);
    let mut commit = |head: &str, fee: Fun, msg: &str| {
        r.write("pay.atto", &source(head, &[], &[fee, other()]));
        r.commit(msg)
    };
    let add = commit(
        "",
        fun(
            "fee",
            &["int"],
            "  if p0 > 9 {\n    return 10;\n  }\n  return 5;",
            &[],
        ),
        "add",
    );
    let literal = commit(
        "",
        fun(
            "fee",
            &["int"],
            "  if p0 > 9 {\n    return 20;\n  }\n  return 5;",
            &[],
        ),
        "literal",
    );
    let guard = commit(
        "",
        fun(
            "fee",
            &["int"],
            "  if p0 > 7 {\n    return 20;\n  }\n  return 5;",
            &[],
        ),
        "guard",
    );
    let format = commit(
        "",
        fun(
            "fee",
            &["int"],
            "  if p0 > 7 {\n      return 20; // twenty\n  }\n  return 5;",
            &[],
        ),
        "format",
    );
    let body = commit(
        "",
        fun(
            "fee",
            &["int"],
            "  if p0 > 7 {\n      return 20;\n  }\n  return -5;",
            &[],
        ),
        "body",
    );
    let call = commit(
        "",
        fun(
            "fee",
            &["int"],
            "  if p0 > 7 {\n      return 20;\n  }\n  return other();",
            &["other/0"],
        ),
        "call",
    );
    let shift = commit(
        "// a\n// b\n",
        fun(
            "fee",
            &["int"],
            "  if p0 > 7 {\n      return 20;\n  }\n  return other();",
            &["other/0"],
        ),
        "shift",
    );
    let typed = commit(
        "// a\n// b\n",
        fun(
            "fee",
            &["long"],
            "  if p0 > 7 {\n      return 20;\n  }\n  return other();",
            &["other/0"],
        ),
        "type",
    );
    let arity = commit(
        "// a\n// b\n",
        fun(
            "fee",
            &["long", "int"],
            "  if p0 > 7 {\n      return 20;\n  }\n  return other();",
            &["other/0"],
        ),
        "arity",
    );
    let report = r.facts();
    assert_eq!(
        (
            &report["complete"],
            &report["partial"],
            &report["remaining"]
        ),
        (&json!(9), &json!(0), &json!(0))
    );
    let v = r.of("fee");
    assert_eq!(v["fn_key"], "pay.atto::fee/2");
    assert_eq!(
        brief(&v),
        vec![
            entry(&arity, "modified", &["signature"]),
            entry(&typed, "modified", &["signature"]),
            // `shift` only moved it down the file.
            entry(&call, "modified", &["call_edge"]),
            entry(&body, "modified", &["body"]),
            entry(&format, "modified", &["formatting"]),
            entry(&guard, "modified", &["guard"]),
            entry(&literal, "modified", &["literal_only"]),
            entry(&add, "added", &[]),
        ]
    );
    assert!(!brief(&v).iter().any(|c| c.0 == shift));
    assert_eq!(v["changes"][0]["old_key"], "pay.atto::fee/1");
    assert_eq!(
        v["changes"][1]["detail"]["signature"],
        json!({"from": "(int): int", "to": "(long): int"})
    );
    assert_eq!(
        v["changes"][5]["detail"]["guards_added"],
        json!(["if: p0 > 7"])
    );
    assert!(v["changes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["basis"] == "structural" && c["certainty"] == "EXACT"));
    assert_eq!(v["gaps"], json!([]));
    assert_eq!(brief(&r.of("other")), vec![entry(&add, "added", &[])]);
}

#[test]
fn history_follows_a_file_rename_and_short_names_mean_the_current_function() {
    let mut r = Repo::new();
    let text = |n: u32| {
        source(
            "",
            &[],
            &[fun(
                "rate",
                &["int"],
                &format!("  const a = 1;\n  const b = 2;\n  return p0 * {n};"),
                &[],
            )],
        )
    };
    r.write("old.atto", &text(2));
    let add = r.commit("add");
    r.git(&["mv", "old.atto", "new.atto"]);
    let moved = r.commit("move");
    r.write("new.atto", &text(3));
    let edit = r.commit("edit");
    r.facts();
    let v = r.of("rate");
    assert_eq!(v["fn_key"], "new.atto::rate/1");
    assert_eq!(
        brief(&v),
        vec![
            entry(&edit, "modified", &["literal_only"]),
            entry(&moved, "moved", &[]),
            entry(&add, "added", &[])
        ]
    );
    // The line form names the same function, and the old name still works.
    assert_eq!(r.of("new.atto:3")["fn_key"], "new.atto::rate/1");
    assert_eq!(
        brief(&r.of("old.atto::rate/1")),
        vec![entry(&add, "added", &[])]
    );
    for bad in ["nothing", "new.atto:99", "old.atto:3"] {
        assert!(
            history_fn::fn_in_repo(&r.root(), &r.db(), bad, 50).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_rejected_file_is_a_gap_and_never_reported_as_unchanged() {
    let mut r = Repo::new();
    let text = |n: u32| source("", &[], &[fun("fee", &[], &format!("  return {n};"), &[])]);
    r.write("pay.atto", &text(1));
    let add = r.commit("add");
    r.write("pay.atto", &(text(2) + "//@reject\n"));
    let broke = r.commit("break");
    r.write("pay.atto", &text(3));
    let fixed = r.commit("repair");
    let report = r.facts();
    assert_eq!(
        (&report["complete"], &report["partial"]),
        (&json!(1), &json!(2))
    );
    let v = r.of("fee");
    assert_eq!(brief(&v), vec![entry(&add, "added", &[])]);
    let gaps: Vec<(&str, &str, &str)> = v["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["sha"].as_str().unwrap(),
                g["side"].as_str().unwrap(),
                g["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        gaps,
        vec![
            (fixed.as_str(), "before", "E_TEST: not supported"),
            (broke.as_str(), "after", "E_TEST: not supported")
        ]
    );
    assert_eq!(
        r.suspects("pay.atto:2")["channels"]["same_entity"],
        "partial: see gaps"
    );

    // Rejected at HEAD: the channels say why instead of ranking on nothing.
    r.write("pay.atto", &(text(4) + "//@reject\n"));
    r.commit("break again");
    r.facts();
    let s = r.suspects("pay.atto:2");
    for c in ["same_entity", "upstream"] {
        assert_eq!(
            s["channels"][c],
            "unavailable: no facts for this file: E_TEST: not supported"
        );
    }
    assert_eq!(s["channels"]["proximity"], "used");
}

#[test]
fn files_are_compiled_with_the_imports_of_their_own_commit() {
    let mut r = Repo::new();
    let base = |n: u32| source("", &[], &[fun("rate", &[], &format!("  return {n};"), &[])]);
    let top = |n: u32| {
        source(
            "",
            &["lib/base.atto"],
            &[fun(
                "fee",
                &[],
                &format!("  return rate() + {n};"),
                &["lib/base.atto::rate/0"],
            )],
        )
    };
    r.write("lib/base.atto", &base(1));
    r.write("top.atto", &top(1));
    let add = r.commit("add");
    r.write("top.atto", &top(2));
    let edit = r.commit("edit top");
    r.write("lib/base.atto", &base(2));
    let rate = r.commit("edit base");
    // Gone from HEAD and the worktree, which must not matter for older commits.
    std::fs::remove_file(r.root().join("lib/base.atto")).unwrap();
    r.write(
        "top.atto",
        &source("", &[], &[fun("fee", &[], "  return 2;", &[])]),
    );
    let drop = r.commit("drop base");
    let report = r.facts();
    assert_eq!(
        (&report["complete"], &report["partial"]),
        (&json!(4), &json!(0)),
        "{report}"
    );
    assert_eq!(
        brief(&r.of("fee")),
        vec![
            entry(&drop, "modified", &["call_edge"]),
            entry(&edit, "modified", &["literal_only"]),
            entry(&add, "added", &[])
        ]
    );
    assert_eq!(
        brief(&r.of("rate")),
        vec![
            entry(&drop, "removed", &[]),
            entry(&rate, "modified", &["literal_only"]),
            entry(&add, "added", &[])
        ]
    );
    // `top` version 2 was compiled against both versions of its import.
    assert_eq!(
        r.compiled(),
        [
            "lib/base.atto",
            "lib/base.atto",
            "top.atto",
            "top.atto",
            "top.atto",
            "top.atto"
        ]
    );
    // Nothing is compiled twice.
    let again = r.facts();
    assert_eq!(
        (&again["analyzed"], &again["files_compiled"]),
        (&json!(0), &json!(0))
    );
    assert!(r.compiled().is_empty());
}

#[test]
fn suspects_reach_a_change_in_another_file_through_the_call_graph() {
    let mut r = Repo::new();
    let rate = |n: u32| source("", &[], &[fun("rate", &[], &format!("  return {n};"), &[])]);
    let mid = || {
        source(
            "",
            &["rate.atto"],
            &[fun("mid", &[], "  return rate();", &["rate.atto::rate/0"])],
        )
    };
    let fee = |n: u32, tail: &str| {
        let body = format!("  const a = {n};\n  const b = 2;\n  const c = 3;\n  const d = 4;\n  const e = 5;\n  return mid(){tail};");
        source(
            "",
            &["mid.atto", "rate.atto"],
            &[fun(
                "fee",
                &[],
                &body,
                &["mid.atto::mid/0", "builtin:stdio.println"],
            )],
        )
    };
    r.write("rate.atto", &rate(1));
    r.write("mid.atto", &mid());
    r.write("fee.atto", &fee(1, ""));
    r.write(
        "alone.atto",
        &source("", &[], &[fun("alone", &[], "  return 1;", &[])]),
    );
    let add = r.commit("add");
    history::update(&UpdateOptions::new(&r.root())).unwrap();
    let before = r.suspects("fee.atto:7");
    assert_eq!(
        before["channels"]["upstream"],
        "unavailable: no function facts; run `atto-index hist facts`"
    );

    r.write("rate.atto", &rate(2));
    let upstream = r.commit("rate");
    r.write("fee.atto", &fee(9, ""));
    let same = r.commit("fee, far from the line");
    r.write(
        "alone.atto",
        &source("", &[], &[fun("alone", &[], "  return 2;", &[])]),
    );
    let unrelated = r.commit("alone");
    r.facts();
    let v = r.suspects("fee.atto:7");
    assert_eq!(v["channels"]["same_entity"], "used");
    assert_eq!(v["channels"]["upstream"], "partial: callees only");
    assert_eq!(v["function"]["fn_key"], "fee.atto::fee/0");
    assert_eq!(v["function"]["upstream_functions"], 2);
    let by = |sha: &str| {
        v["suspects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["sha"] == sha)
            .cloned()
    };
    assert!(by(&unrelated).is_none());
    let s = by(&same).unwrap();
    assert_eq!(s["reasons"][0]["channel"], "same_entity");
    assert_eq!(
        (
            &s["score_terms"]["same_entity"],
            &s["score_terms"]["aspect"]
        ),
        (&json!(40), &json!(4))
    );
    let u = by(&upstream).unwrap();
    let reason = &u["reasons"][0];
    assert_eq!(
        (
            &reason["channel"],
            &reason["via"],
            &reason["depth"],
            &reason["certainty"]
        ),
        (
            &json!("upstream"),
            &json!("callee"),
            &json!(2),
            &json!("MAY")
        )
    );
    assert_eq!(
        reason["path"],
        json!(["fee.atto::fee/0", "mid.atto::mid/0", "rate.atto::rate/0"])
    );
    assert!(s["score"].as_i64() > u["score"].as_i64());
    // The first commit both wrote the line and declared the function.
    let first = by(&add).unwrap();
    assert!(first["score_terms"]["proximity"].is_i64() || first["score_terms"]["inside"].is_i64());
    assert_eq!(first["score_terms"]["same_entity"], 40);

    // `--since` applies to these channels as well.
    let since = history::suspects_in_repo(&history::SuspectsRequest {
        repo: &r.root(),
        db: &r.db(),
        loc: "fee.atto:7",
        radius: 1,
        limit: 20,
        since: Some(&upstream),
    })
    .unwrap();
    assert_eq!(since["candidates"], 1);
}

#[test]
fn a_run_resumes_and_a_new_compiler_revisits_only_commits_with_gaps() {
    let mut r = Repo::new();
    let text = |n: u32| source("", &[], &[fun("fee", &[], &format!("  return {n};"), &[])]);
    for n in 1..=4 {
        r.write(
            "pay.atto",
            &(text(n) + if n == 2 { "//@reject\n" } else { "" }),
        );
        r.commit("edit");
    }
    history::update(&UpdateOptions::new(&r.root())).unwrap();
    let mut o = r.options();
    o.max_commits = 1;
    let first = history_fn::backfill(&o).unwrap();
    assert_eq!(
        (&first["analyzed"], &first["remaining"]),
        (&json!(1), &json!(3))
    );
    let gap = r.of("fee")["gaps"][0].as_str().unwrap().to_string();
    assert!(gap.starts_with("3 commit(s)"), "{gap}");
    let rest = history_fn::backfill(&r.options()).unwrap();
    assert_eq!(
        (&rest["analyzed"], &rest["partial"]),
        (&json!(3), &json!(2))
    );
    assert_eq!(history_fn::backfill(&r.options()).unwrap()["analyzed"], 0);

    // This one understands the rejected version.
    r.install(&COMPILER.replace("//@reject'", "//@never'"));
    let revisit = history_fn::backfill(&r.options()).unwrap();
    assert_eq!(
        (&revisit["analyzed"], &revisit["complete"]),
        (&json!(2), &json!(2))
    );
    let v = r.of("fee");
    assert_eq!(
        (v["changes"].as_array().unwrap().len(), &v["gaps"]),
        (4, &json!([]))
    );
}

#[test]
fn a_compiler_breakdown_is_a_gap_that_the_next_run_retries() {
    let mut r = Repo::new();
    r.write(
        "pay.atto",
        &(source("", &[], &[fun("fee", &[], "  return 1;", &[])]) + "//@crash\n"),
    );
    let add = r.commit("add");
    let report = r.facts();
    assert_eq!(
        (&report["partial"], &report["files_at_head"]["accepted"]),
        (&json!(1), &json!(0))
    );
    std::fs::write(r.dir.join("fixed"), "").unwrap();
    assert_eq!(history_fn::backfill(&r.options()).unwrap()["complete"], 1);
    assert_eq!(brief(&r.of("fee")), vec![entry(&add, "added", &[])]);
}

#[test]
fn unusual_trees_are_handled_and_the_worktree_is_never_read() {
    let mut r = Repo::new();
    let text = |n: u32| source("", &[], &[fun("fee", &[], &format!("  return {n};"), &[])]);
    r.write("a.atto", &text(1));
    std::os::unix::fs::symlink("/etc/passwd", r.root().join("link.atto")).unwrap();
    r.commit("a file");
    // The same name becomes a directory, then a file again.
    std::fs::remove_file(r.root().join("a.atto")).unwrap();
    r.write("a.atto/b.atto", &text(2));
    r.commit("a directory");
    std::fs::remove_dir_all(r.root().join("a.atto")).unwrap();
    r.write("a.atto", &text(3));
    let last = r.commit("a file again");
    r.write("a.atto", "not what was committed");
    let report = r.facts();
    assert_eq!(report["analyzed"], 3);
    assert_eq!(report["files_at_head"]["without_facts"], 0, "{report}");
    assert!(!r.compiled().contains(&"link.atto".to_string()));
    assert_eq!(brief(&r.of("a.atto::fee/0"))[0].0, last);
    assert_eq!(
        std::fs::read_to_string(r.root().join("a.atto")).unwrap(),
        "not what was committed"
    );
}

#[test]
fn cli_runs_facts_and_fn_and_reports_missing_steps() {
    let mut r = Repo::new();
    r.write(
        "pay.atto",
        &source("", &[], &[fun("fee", &[], "  return 1;", &[])]),
    );
    r.commit("add");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_atto-index"))
            .current_dir(r.root())
            .arg("hist")
            .args(args)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let attoc = r.dir.join("attoc");
    let attoc = attoc.to_str().unwrap();
    assert!(run(&["facts", "--attoc", attoc]).2.contains("hist update"));
    assert!(run(&["update"]).0);
    assert!(run(&["fn", "fee"]).2.contains("hist facts"));
    for bad in [
        &["facts", "x"][..],
        &["facts", "--jobs", "0"],
        &["facts", "--max-commits", "0"],
        &["fn"],
        &["fn", "fee", "--limit", "0"],
    ] {
        assert!(!run(bad).0, "{bad:?}");
    }
    let (ok, out, e) = run(&["facts", "--attoc", attoc, "--jobs", "1"]);
    assert!(ok, "{e}");
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["function_changes"],
        1
    );
    let (ok, out, e) = run(&["fn", "fee"]);
    assert!(ok, "{e}");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["total"], 1);
}

#[test]
fn real_compiler_follows_an_import_through_history() {
    let Some(attoc) = std::env::var_os("ATTOC") else {
        eprintln!("SKIP: set ATTOC to an attoc that indexes files with imports");
        return;
    };
    let mut r = Repo::new();
    let rate = |n: u32| format!("pub fnc rate(int x): int {{\n  return x * {n};\n}}\n");
    let fee = |g: &str| {
        format!("import rate from \"./rate.atto\";\n\npub fnc main(): int {{\n  const int a = 7;\n  if {g} {{\n    return rate(a);\n  }}\n  return 5;\n}}\n")
    };
    r.write("src/rate.atto", &rate(2));
    r.write("src/main.atto", &fee("a > 1"));
    let add = r.commit("add");
    r.write("src/rate.atto", &rate(3));
    let literal = r.commit("rate");
    r.write("src/main.atto", &fee("a >= 1"));
    let guard = r.commit("guard");
    history::update(&UpdateOptions::new(&r.root())).unwrap();
    let mut o = r.options();
    o.attoc = Path::new(&attoc).canonicalize().unwrap();
    let report = history_fn::backfill(&o).unwrap();
    assert_eq!(
        (&report["complete"], &report["partial"]),
        (&json!(3), &json!(0)),
        "{report}"
    );
    assert_eq!(
        brief(&r.of("main")),
        vec![
            entry(&guard, "modified", &["guard"]),
            entry(&add, "added", &[])
        ]
    );
    let v = r.suspects("src/main.atto:6");
    let s = v["suspects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["sha"] == literal.as_str())
        .unwrap();
    assert_eq!(s["reasons"][0]["fn_key"], "src/rate.atto::rate/1");
    assert_eq!(s["reasons"][0]["aspects"], json!(["literal_only"]));
}
