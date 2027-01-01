//! Calls between files: storage, queries and what makes them stale.
//!
//! The refresh tests drive `update` with a stand-in compiler that hands out
//! facts written by the test. They check the index, not the Atto language; the
//! last test uses a real `attoc` when ATTOC is set.
#![cfg(unix)]
use atto_index::{
    facts,
    ingest::{read_local_bundle, replace_unit},
    query::Index,
    store::Store,
    update::{hex_sha256, staleness, update, UpdateOptions},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const COMPILER: &str = r#"#!/bin/sh
here=$(dirname "$0")
while [ $# -gt 0 ]; do
  case "$1" in
    --index) out=$2; shift ;;
    --index-unit) unit=$2; shift ;;
  esac
  shift
done
echo "$unit" >> "$here/log"
cp "$here/facts/$unit.jsonl" "$out" || exit 2
grep -q '"outcome":"accepted"' "$out"
"#;
const PROBE: &str = "pub fnc main(): int {\n  return 0;\n}\n";

/// Facts for a file of one function that calls `callees`, which live in the
/// files named by `imports`.
fn unit_facts(path: &str, source: &str, name: &str, callees: &[&str], imports: &[(&str, Option<String>)]) -> String {
    let header = json!({"kind":"unit","schema":facts::SCHEMA,"unit":path,
        "source_sha256":hex_sha256(source.as_bytes()),"compiler":"stand-in","compiler_version":"1",
        "compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"lines":1,
        "dependencies":imports.iter().map(|(u, s)| json!({"unit":u,"sha256":s})).collect::<Vec<_>>()});
    let id = format!("{name}/0");
    let mut out = vec![header, json!({"kind":"function","id":id,"qname":name,"arity":0,"owner":"top",
        "ret":"int","suspends":false,"line":1,"col":1,"end_line":1,"coverage":"full","gaps":[],"rejected":null})];
    for callee in callees {
        out.push(json!({"kind":"call","fn":id,"callee":callee,"call_kind":"call","certainty":"EXACT",
            "line":1,"col":1,"guard":null,"args":[]}));
        out.push(json!({"kind":"flow","fn":id,"dst":format!("{id}#return"),"src":format!("{callee}#return"),
            "rel":"RETURNED_FROM","line":1,"col":1,"guard":null}));
    }
    out.iter().map(|v| v.to_string() + "\n").collect()
}

struct Workspace {
    dir: PathBuf,
    files: BTreeMap<&'static str, (String, &'static str, &'static [&'static str], &'static [&'static str])>,
    store: Store,
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("atto-imports-{}-{}", std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(dir.join("facts")).unwrap();
        fs::create_dir(dir.join("ws")).unwrap();
        let dir = dir.canonicalize().unwrap();
        fs::write(dir.join("attoc"), COMPILER).unwrap();
        fs::set_permissions(dir.join("attoc"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("facts/probe.atto.jsonl"), unit_facts("probe.atto", PROBE, "main", &[], &[])).unwrap();
        Workspace { dir, files: BTreeMap::new(), store: Store::open_memory().unwrap() }
    }
    fn write(&mut self, path: &'static str, source: &str, name: &'static str,
        callees: &'static [&'static str], imports: &'static [&'static str]) {
        fs::write(self.dir.join("ws").join(path), source).unwrap();
        self.files.insert(path, (source.into(), name, callees, imports));
    }
    fn edit(&mut self, path: &'static str, source: &str) {
        let (_, name, callees, imports) = self.files[path].clone();
        self.write(path, source, name, callees, imports);
    }
    fn remove(&mut self, path: &str) {
        fs::remove_file(self.dir.join("ws").join(path)).unwrap();
        self.files.remove(path);
    }
    fn sha(&self, path: &str) -> Option<String> {
        self.files.get(path).map(|f| hex_sha256(f.0.as_bytes()))
    }
    fn options(&self) -> UpdateOptions {
        UpdateOptions { root: self.dir.join("ws"), attoc: self.dir.join("attoc"), jobs: 2,
            force: false, compiler_git_sha: None }
    }
    /// Refresh, and return the files the compiler was asked about.
    fn update(&mut self) -> BTreeSet<String> {
        for (path, (source, name, callees, imports)) in &self.files {
            let imports: Vec<_> = imports.iter().map(|i| (*i, self.sha(i))).collect();
            // A call can only be resolved into a file that is there.
            let callees: Vec<_> = callees.iter().copied()
                .filter(|c| self.files.contains_key(c.split("::").next().unwrap())).collect();
            fs::write(self.dir.join(format!("facts/{path}.jsonl")),
                unit_facts(path, source, name, &callees, &imports)).unwrap();
        }
        self.run().unwrap()
    }
    fn run(&mut self) -> Result<BTreeSet<String>, String> {
        let _ = fs::remove_file(self.dir.join("log"));
        let options = self.options();
        update(&mut self.store, &options)?;
        Ok(fs::read_to_string(self.dir.join("log")).unwrap().lines()
            .filter(|l| *l != "probe.atto").map(str::to_owned).collect())
    }
    fn callers(&self, function: &str) -> Vec<String> {
        let tree = Index::new(&self.store.conn).call_tree(function, true, 5, 100).unwrap();
        tree["edges"].as_array().unwrap().iter()
            .map(|e| e["from_key"].as_str().unwrap().to_owned()).collect()
    }
    fn stale(&self) -> Value {
        staleness(&self.store, &self.dir.join("ws")).unwrap()["stale"].clone()
    }
}
fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| p.to_string()).collect()
}
/// `top` calls `mid`, which calls `base`; `alone` imports nothing.
fn chain() -> Workspace {
    let mut w = Workspace::new();
    w.write("base.atto", "base 1", "base", &[], &[]);
    w.write("mid.atto", "mid 1", "mid", &["base.atto::base/0"], &["base.atto"]);
    w.write("top.atto", "top 1", "top", &["mid.atto::mid/0"], &["base.atto", "mid.atto"]);
    w.write("alone.atto", "alone 1", "alone", &[], &[]);
    w
}

#[test]
fn callers_are_found_across_files() {
    let mut w = chain();
    assert_eq!(w.update().len(), 4);
    assert_eq!(w.callers("base"), ["mid.atto::mid/0", "top.atto::top/0"]);
    let lineage: i64 = w.store.conn.query_row(
        "SELECT count(*) FROM flows WHERE src='base.atto::base/0#return' AND fn='mid.atto::mid/0'",
        [], |r| r.get(0)).unwrap();
    assert_eq!(lineage, 1);
}

#[test]
fn editing_a_file_rechecks_every_file_that_imports_it_and_no_other() {
    let mut w = chain();
    w.update();
    assert_eq!(w.update(), set(&[]));
    w.edit("base.atto", "base 2");
    assert_eq!(w.stale(), json!(["base.atto", "mid.atto", "top.atto"]));
    assert_eq!(w.update(), set(&["base.atto", "mid.atto", "top.atto"]));
    assert_eq!(w.stale(), json!([]));
    // The new hashes were stored even though the importers' own facts are the same.
    assert_eq!(w.update(), set(&[]));
    w.edit("top.atto", "top 2");
    assert_eq!(w.update(), set(&["top.atto"]));
    w.edit("alone.atto", "alone 2");
    assert_eq!(w.update(), set(&["alone.atto"]));
    assert_eq!(w.callers("base"), ["mid.atto::mid/0", "top.atto::top/0"]);
}

#[test]
fn removing_and_restoring_an_imported_file_rechecks_its_importers() {
    let mut w = chain();
    w.update();
    w.remove("base.atto");
    assert_eq!(w.stale(), json!(["mid.atto", "top.atto"]));
    assert_eq!(w.update(), set(&["mid.atto", "top.atto"]));
    assert_eq!(w.update(), set(&[]));
    assert_eq!(w.callers("mid"), ["top.atto::top/0"]);
    let left: i64 = w.store.conn.query_row(
        "SELECT count(*) FROM calls WHERE callee LIKE 'base.atto::%'", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
    w.write("base.atto", "base 1", "base", &[], &[]);
    assert_eq!(w.update(), set(&["base.atto", "mid.atto", "top.atto"]));
    assert_eq!(w.callers("base"), ["mid.atto::mid/0", "top.atto::top/0"]);
}

#[test]
fn an_unreadable_import_waits_for_that_file_to_change() {
    let mut w = Workspace::new();
    w.write("big.atto", "big 1", "big", &[], &[]);
    w.write("user.atto", "user 1", "user", &[], &["big.atto"]);
    w.update();
    // The compiler could not read big.atto; the refresh still knows its content.
    let source = w.files["user.atto"].0.clone();
    fs::write(w.dir.join("facts/user.atto.jsonl"),
        unit_facts("user.atto", &source, "user", &[], &[("big.atto", None)])).unwrap();
    let mut options = w.options();
    options.force = true;
    update(&mut w.store, &options).unwrap();
    assert_eq!(w.run().unwrap(), set(&[]));
    w.edit("big.atto", "big 2");
    assert_eq!(w.update(), set(&["big.atto", "user.atto"]));
}

#[test]
fn a_file_that_changes_while_its_importer_is_checked_aborts_the_refresh() {
    let mut w = chain();
    w.update();
    let generation = w.store.generation().unwrap();
    w.edit("top.atto", "top 2");
    let other = Some(hex_sha256(b"base, briefly different"));
    fs::write(w.dir.join("facts/top.atto.jsonl"), unit_facts("top.atto", "top 2", "top",
        &["mid.atto::mid/0"], &[("base.atto", other), ("mid.atto", w.sha("mid.atto"))])).unwrap();
    assert!(w.run().unwrap_err().contains("changed during refresh"));
    assert_eq!(w.store.generation().unwrap(), generation);
    assert_eq!(w.stale(), json!(["top.atto"]));
}

#[test]
fn a_foreign_key_needs_a_readable_declared_dependency() {
    let sha = Some(hex_sha256(b"x"));
    let ingest = |callee: &str, imports: &[(&str, Option<String>)]| {
        let text = unit_facts("a.atto", "a", "f", &[callee], imports);
        let mut store = Store::open_memory().unwrap();
        facts::parse(&text).and_then(|u| replace_unit(&mut store, &u, Some("a"), 1, 0)).map(|_| ())
    };
    ingest("b.atto::g/0", &[("b.atto", sha.clone())]).unwrap();
    for (callee, imports) in [
        ("b.atto::g/0", vec![]),
        ("b.atto::g/0", vec![("c.atto", sha.clone())]),
        ("b.atto::g/0", vec![("b.atto", None)]),
        ("b.atto::", vec![("b.atto", sha.clone())]),
        ("b.atto::g::h/0", vec![("b.atto", sha.clone())]),
    ] {
        assert!(ingest(callee, &imports).unwrap_err().contains("dependency manifest"), "{callee} {imports:?}");
    }
    for imports in [
        vec![("a.atto", sha.clone())],
        vec![("b.atto", sha.clone()), ("b.atto", sha.clone())],
        vec![("../b.atto", sha.clone())],
        vec![("b.atto", Some("short".into()))],
    ] {
        assert!(ingest("g/0", &imports).is_err(), "{imports:?}");
    }
    // A unit can call into another file but never declare something there.
    let owned = unit_facts("a.atto", "a", "f", &[], &[("b.atto", sha)]).replace("\"f/0\"", "\"b.atto::f/0\"");
    let unit = facts::parse(&owned).unwrap();
    assert!(replace_unit(&mut Store::open_memory().unwrap(), &unit, Some("a"), 1, 0).is_err());
}

#[test]
fn retained_bundles_keep_the_dependencies_that_justify_their_keys() {
    let text = unit_facts("a.atto", "a", "f", &["b.atto::g/0"], &[("b.atto", Some(hex_sha256(b"b"))), ("c.atto", None)]);
    let unit = facts::parse(&text).unwrap();
    let mut store = Store::open_memory().unwrap();
    let generation = replace_unit(&mut store, &unit, Some("a"), 1, 0).unwrap().generation;
    assert_eq!(replace_unit(&mut store, &unit, Some("a"), 1, 0).unwrap().generation, generation);
    let receipt: String = store.conn.query_row("SELECT fact_sha256 FROM unit_fact_receipts", [], |r| r.get(0)).unwrap();
    let bundle = read_local_bundle(&store, "a.atto", generation, &unit.sha256, &receipt).unwrap().unwrap();
    let again = facts::parse(std::str::from_utf8(&bundle.payload).unwrap()).unwrap();
    assert_eq!(again.dependencies, unit.dependencies);
    // The same source checked against different imported content is a new fact.
    let mut moved = unit.clone();
    moved.dependencies[0].sha256 = Some(hex_sha256(b"b, edited"));
    assert_eq!(replace_unit(&mut store, &moved, Some("a"), 1, 0).unwrap().generation, generation + 1);
    // With the same imports, different facts are still a contradiction.
    moved.lines += 1;
    assert!(replace_unit(&mut store, &moved, Some("a"), 1, 0).err().unwrap().contains("divergent"));
}

#[test]
fn real_compiler_facts_connect_files() {
    let Some(attoc) = std::env::var_os("ATTOC") else {
        eprintln!("SKIP: set ATTOC to an attoc that indexes files with imports");
        return;
    };
    let mut w = Workspace::new();
    let files = [
        ("text.atto", "define module text as\n  pub fnc twice(int x): int { return x + x; }\nend\n"),
        ("math.atto", "pub fnc square(int x): int { return x * x; }\n"),
        ("mid.atto", "import square from \"./math.atto\";\npub fnc quad(int x): int { return square(square(x)); }\n"),
        ("main.atto", "import module text from \"./text\";\nimport quad from \"./mid.atto\";\npub fnc main(): int { return text.twice(quad(3)); }\n"),
    ];
    for (path, source) in files {
        fs::write(w.dir.join("ws").join(path), source).unwrap();
    }
    let mut options = w.options();
    options.attoc = PathBuf::from(attoc);
    let count = |v: Value| v["reindexed"].as_u64().unwrap();
    assert_eq!(count(update(&mut w.store, &options).unwrap()), 4);
    assert_eq!(w.callers("math.atto::square/1"), ["mid.atto::quad/1", "mid.atto::quad/1", "main.atto::main/0"]);
    assert_eq!(w.callers("text.twice"), ["main.atto::main/0"]);
    assert_eq!(count(update(&mut w.store, &options).unwrap()), 0);
    fs::write(w.dir.join("ws/math.atto"), "// moved\npub fnc square(int x): int { return x * x; }\n").unwrap();
    assert_eq!(count(update(&mut w.store, &options).unwrap()), 3);
    fs::write(w.dir.join("ws/text.atto"), "define module text as\n  fnc twice(int x): int { return x + x; }\nend\n").unwrap();
    assert_eq!(count(update(&mut w.store, &options).unwrap()), 2);
    assert_eq!(w.callers("text.twice"), Vec::<String>::new());
}
