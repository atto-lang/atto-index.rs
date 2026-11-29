//! Cross-compiler parity: atto-source.rs (`attoc --index`) and
//! atto-source.java (`--index-facts-v1`) must emit identical position-free
//! facts for the same source. tests/parity/<case>.{atto,rs.jsonl,java.jsonl}
//! are real compiler outputs; regenerate them with tests/parity/regen.sh.

use std::path::Path;

fn read(n: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/parity")
            .join(n),
    )
    .unwrap()
}

const CASES: &[&str] = &["bools", "chain", "nested", "pay", "reassign"];

#[test]
fn rs_and_java_facts_are_identical_position_free() {
    let mut facts = 0;
    for c in CASES {
        // A matching claimed digest is insufficient: bind both streams to
        // the actual fixture bytes and require distinct producer identities.
        let source = read(&format!("{c}.atto"));
        let rs = atto_index::facts::parse(&read(&format!("{c}.rs.jsonl"))).unwrap();
        let java = atto_index::facts::parse(&read(&format!("{c}.java.jsonl"))).unwrap();
        let expected = atto_index::update::hex_sha256(source.as_bytes());
        assert_eq!(rs.sha256, expected, "{c}: Rust source digest mismatch");
        assert_eq!(java.sha256, expected, "{c}: Java source digest mismatch");
        assert_eq!(rs.compiler, "atto-source.rs");
        assert_eq!(java.compiler, "atto-source.java");
        assert_eq!(rs.outcome, "accepted");
        assert_eq!(java.outcome, "accepted");
        for unit in [&rs, &java] {
            let functions: Vec<_> = unit
                .records
                .iter()
                .filter(|r| r["kind"] == "function")
                .collect();
            assert!(!functions.is_empty(), "{c}: empty function inventory");
            assert!(
                functions
                    .iter()
                    .all(|r| r["coverage"] == "full"
                        && r["gaps"].as_array().is_some_and(Vec::is_empty)),
                "{c}: incomplete fixture is not full-profile evidence"
            );
        }
        let v = atto_index::parity::compare(
            &read(&format!("{c}.rs.jsonl")),
            &read(&format!("{c}.java.jsonl")),
        )
        .unwrap();
        assert_eq!(v["equal"], true, "{c}: {v:#}");
        facts += v["by_kind"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["matched"].as_i64().unwrap())
            .sum::<i64>();
    }
    assert!(facts >= 264, "corpus shrank: {facts}");
}

#[test]
fn parity_detects_a_single_differing_fact() {
    let rs = read("nested.rs.jsonl");
    let java = read("nested.java.jsonl").replacen(
        "\"rel\":\"COPIED_FROM\"",
        "\"rel\":\"DERIVED_FROM\"",
        1,
    );
    let v = atto_index::parity::compare(&rs, &java).unwrap();
    assert_eq!(v["equal"], false);
    assert_eq!(v["only_left"].as_array().unwrap().len(), 1);
    assert_eq!(v["only_right"].as_array().unwrap().len(), 1);
    // different source bytes are never "equal"
    let other = read("chain.java.jsonl");
    assert_eq!(
        atto_index::parity::compare(&rs, &other).unwrap()["equal"],
        false
    );
}

#[test]
fn source_bound_parity_rejects_vacuous_or_unbound_matches(){
    use atto_index::parity::compare_source_bound;
    let l=read("pay.rs.jsonl");let r=read("pay.java.jsonl");let src=read("pay.atto");
    let v=compare_source_bound(&l,&r,src.as_bytes()).unwrap();
    assert_eq!(v["source_bound_profile_match"],true);
    assert_eq!(compare_source_bound(&l,&l,src.as_bytes()).unwrap()["source_bound_profile_match"],false);
    assert_eq!(compare_source_bound(&l,&r,b"not the source").unwrap()["source_bound_profile_match"],false);
    let empty_l=l.lines().next().unwrap();let empty_r=r.lines().next().unwrap();
    let v=compare_source_bound(empty_l,empty_r,src.as_bytes()).unwrap();
    assert_eq!(v["equal"],true);assert_eq!(v["source_bound_profile_match"],false);
    let partial=|s:&str|s.lines().map(|line|{
        let mut v:serde_json::Value=serde_json::from_str(line).unwrap();
        if v["kind"]=="function"{v["coverage"]=serde_json::json!("partial");}
        v.to_string()
    }).collect::<Vec<_>>().join("\n");
    assert_eq!(compare_source_bound(&partial(&l),&partial(&r),src.as_bytes()).unwrap()["source_bound_profile_match"],false);
}


#[test]
fn source_bound_admission_rejects_every_combination_of_eight_blockers() {
    use atto_index::parity::compare_source_bound;
    use serde_json::{json, Value};

    let source = read("pay.atto");
    let parse = |s: &str| -> Vec<Value> {
        s.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    };
    let encode = |records: &[Value]| -> String {
        records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
    };
    let left = parse(&read("pay.rs.jsonl"));
    let right = parse(&read("pay.java.jsonl"));
    // Each bit is independently sufficient to invalidate the declared profile.
    // Some mutations preserve pairwise equality, so equality alone is inadequate.
    for mask in 0u16..256 {
        let (mut l, mut r) = (left.clone(), right.clone());
        if mask & 1 != 0 { r[0]["compiler"] = json!("atto-source.rs "); }
        if mask & 2 != 0 { l[0]["compiler_version"] = json!(" "); }
        if mask & 4 != 0 {
            for records in [&mut l, &mut r] {
                records[0]["outcome"] = json!("rejected");
            }
        }
        if mask & 8 != 0 {
            for records in [&mut l, &mut r] {
                for f in records.iter_mut().filter(|v| v["kind"] == "function") {
                    f["gaps"] = json!(["unmodeled"]);
                }
            }
        }
        if mask & 16 != 0 {
            for records in [&mut l, &mut r] {
                for f in records.iter_mut().filter(|v| v["kind"] == "function") {
                    f.as_object_mut().unwrap().remove("rejected");
                }
            }
        }
        if mask & 32 != 0 {
            for records in [&mut l, &mut r] {
                records[0]["diagnostic"] = json!("producer rejected body");
            }
        }
        if mask & 64 != 0 {
            let f = r.iter_mut().find(|v| v["kind"] == "function").unwrap();
            f["ret"] = json!("bool");
        }
        let bytes = if mask & 128 != 0 { b"wrong source".as_slice() } else { source.as_bytes() };
        let report = compare_source_bound(&encode(&l), &encode(&r), bytes).unwrap();
        assert_eq!(report["source_bound_profile_match"], mask == 0, "mask {mask}: {report}");
        assert_eq!(report["blockers"].as_array().unwrap().is_empty(), mask == 0);
    }
    for case in CASES {
        let l = read(&format!("{case}.rs.jsonl"));
        let r = read(&format!("{case}.java.jsonl"));
        let src = read(&format!("{case}.atto"));
        assert_eq!(compare_source_bound(&l, &r, src.as_bytes()).unwrap()["source_bound_profile_match"], true, "{case}");
    }
}

#[test]
fn declaration_profile_requires_distinct_canonical_producers_and_versions() {
    use atto_index::parity::compare_declarations;
    use serde_json::{json, Value};
    let source = read("pay.atto");
    let left = read("pay.rs.jsonl");
    let right = read("pay.java.jsonl");
    // Use the scalar fixture's existing declarations; body parity is not claimed.
    let report = compare_declarations(source.as_bytes(), &left, &right).unwrap();
    assert_eq!(report["equal"], true);
    assert_eq!(report["full_fact_parity"], false);
    for (key, value) in [
        ("compiler", json!("atto-source.rs ")),
        ("compiler", json!("atto-source.")),
        ("compiler_version", json!(" ")),
        ("diagnostic", json!("contradictory rejection")),
    ] {
        let mut rows: Vec<Value> = right.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        rows[0][key] = value;
        let mutated = rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        assert!(compare_declarations(source.as_bytes(), &left, &mutated).is_err(), "{key}");
    }
}

#[test]
fn equal_projection_is_not_certified_parity() {
    let rs = read("nested.rs.jsonl");
    let java = read("nested.java.jsonl");
    let report = atto_index::parity::compare(&rs, &java).unwrap();
    assert_eq!(report["parity_candidate"], true);
    assert_eq!(report["parity_certified"], false);
    let same = atto_index::parity::compare(&rs, &rs).unwrap();
    assert_eq!(same["equal"], true);
    assert_eq!(same["distinct_producer_labels"], false);
    assert_eq!(same["parity_candidate"], false);
    let partial_rs = rs.replace("\"coverage\":\"full\"", "\"coverage\":\"partial\"");
    let partial_java = java.replace("\"coverage\":\"full\"", "\"coverage\":\"partial\"");
    let partial = atto_index::parity::compare(&partial_rs, &partial_java).unwrap();
    assert_eq!(partial["equal"], true);
    assert_eq!(partial["full_declared_profile"], false);
    assert_eq!(partial["parity_candidate"], false);
}

#[test]
fn both_parity_profiles_share_declared_producer_grammar() {
    use atto_index::parity::{compare_declarations, compare_source_bound};
    use serde_json::{json, Value};
    let source = read("pay.atto");
    let left = read("pay.rs.jsonl");
    let right = read("pay.java.jsonl");
    for name in ["", "java", "atto-source.", "atto-source.JAVA",
        "atto-source.rs ", "atto-source.rs\t", "atto-source.java/other",
        "atto-source.java\u{200b}", "atto-source.rs"] {
        let mut rows: Vec<Value> = right.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        rows[0]["compiler"] = json!(name);
        let mutated = rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        assert!(compare_declarations(source.as_bytes(), &left, &mutated).is_err(), "{name:?}");
        assert!(!compare_source_bound(&left, &mutated, source.as_bytes()).is_ok_and(|r| r["source_bound_profile_match"] == true), "{name:?}");
    }
    // Future backend names are syntactically admissible but not authenticated.
    for name in ["atto-source.java", "atto-source.llvm", "atto-source.cranelift",
        "atto-source.forge", "atto-source.net", "atto-source.js"] {
        let mut rows: Vec<Value> = right.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        rows[0]["compiler"] = json!(name);
        let mutated = rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        assert_eq!(compare_declarations(source.as_bytes(), &left, &mutated).unwrap()["equal"], true);
        assert_eq!(compare_source_bound(&left, &mutated, source.as_bytes()).unwrap()["source_bound_profile_match"], true);
    }
}

#[test]
fn matching_malformed_record_shapes_cannot_qualify_full_profile() {
    use atto_index::parity::compare_source_bound;
    use serde_json::Value;
    let src = read("pay.atto");
    let l = read("pay.rs.jsonl");
    let r = read("pay.java.jsonl");
    for (kind, key) in [("function","ret"),("function","suspends"),
        ("binding","type"),("binding","mutable"),("binding","param_index"),
        ("ref","access"),("flow","rel"),("guard","negates"),("guard","text"),
        ("call","args"),("call","certainty"),("site","guard"),("site","col")] {
        let mutate = |s: &str| {
            let mut rows: Vec<Value> = s.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let v = rows.iter_mut().find(|v| v["kind"] == kind).unwrap();
            assert!(v.as_object_mut().unwrap().remove(key).is_some());
            rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        };
        let report = compare_source_bound(&mutate(&l),&mutate(&r),src.as_bytes()).unwrap();
        assert_eq!(report["equal"],true,"{kind}.{key}");
        assert_eq!(report["source_bound_profile_match"],false,"{kind}.{key}");
    }
}

#[test]
fn matching_dangling_and_cyclic_lexical_evidence_is_not_full_parity() {
    use atto_index::parity::compare_source_bound;
    use serde_json::{json, Value};
    let source = read("pay.atto");
    let left = read("pay.rs.jsonl");
    let right = read("pay.java.jsonl");
    for mutation in 0..6 {
        let mutate = |s: &str| {
            let mut rows: Vec<Value> = s.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let foreign = rows.iter().find(|r| r["kind"] == "binding" && r["fn"] == "main/0").unwrap()["id"].clone();
            let guard_id = rows.iter().find(|r| r["kind"] == "guard").unwrap()["id"].clone();
            match mutation {
                0 => rows.iter_mut().find(|r| r["kind"] == "ref").unwrap()["binding"] = json!("missing"),
                1 => rows.iter_mut().find(|r| r["kind"] == "ref" && r["fn"] != "main/0").unwrap()["binding"] = foreign,
                2 => rows.iter_mut().find(|r| r["kind"] == "guard").unwrap()["parent"] = guard_id,
                3 => rows.iter_mut().find(|r| r["kind"] == "guard").unwrap()["negates"] = json!([guard_id]),
                4 => rows.iter_mut().find(|r| r["kind"] == "site").unwrap()["guard"] = json!("missing"),
                5 => rows.iter_mut().find(|r| r["kind"] == "call" && r["args"].as_array().is_some_and(|a| !a.is_empty())).unwrap()["args"][0]["reads"] = json!(["missing"]),
                _ => unreachable!(),
            }
            rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        };
        let report = compare_source_bound(&mutate(&left), &mutate(&right), source.as_bytes()).unwrap();
        assert_eq!(report["equal"], true, "{mutation}");
        assert_eq!(report["source_bound_profile_match"], false, "{mutation}");
    }
}

#[test]
fn matching_invalid_parameter_inventories_are_diagnostic_only() {
    use atto_index::parity::{compare, compare_declarations, compare_source_bound};
    use serde_json::{json, Value};
    let source = read("pay.atto");
    let l = read("pay.rs.jsonl");
    let r = read("pay.java.jsonl");
    for mutation in 0..5 {
        let mutate = |text: &str| {
            let mut rows: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let index = rows.iter().position(|v| v["kind"] == "binding" && v["role"] == "param").unwrap();
            match mutation {
                0 => rows[index]["param_index"] = json!(99999),
                1 => rows[index]["param_index"] = Value::Null,
                2 => rows[index]["role"] = json!("local"),
                3 => rows[index]["role"] = json!("unknown"),
                4 => {
                    let function = rows[index]["fn"].clone();
                    rows.iter_mut().find(|v| v["kind"] == "function" && v["id"] == function).unwrap()["arity"] = json!(99999);
                }
                _ => unreachable!(),
            }
            rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        };
        let (a,b) = (mutate(&l),mutate(&r));
        let report = compare(&a,&b).unwrap();
        assert_eq!(report["equal"],true,"{mutation}");
        assert_eq!(report["parity_candidate"],false,"{mutation}");
        assert_eq!(compare_source_bound(&a,&b,source.as_bytes()).unwrap()["source_bound_profile_match"],false,"{mutation}");
        assert!(compare_declarations(source.as_bytes(),&a,&b).is_err(),"{mutation}");
    }
}

#[test]
fn portable_declaration_identifiers_do_not_alias_reserved_key_delimiters() {
    use atto_index::parity::compare_declarations;
    use serde_json::{json,Value};
    let source = read("pay.atto");
    let l = read("pay.rs.jsonl");
    let r = read("pay.java.jsonl");
    for name in ["x#return","x@0","x/y","x::y","x y","0x","é","x\n"] {
        let mutate = |text: &str| {
            let mut rows: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let p = rows.iter_mut().find(|v| v["kind"]=="binding" && v["role"]=="param").unwrap();
            let owner = p["fn"].as_str().unwrap().to_string();
            p["name"] = json!(name);
            p["id"] = json!(format!("{owner}#{name}@0"));
            rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        };
        assert!(compare_declarations(source.as_bytes(), &mutate(&l), &mutate(&r)).is_err(), "{name:?}");
    }
}

#[test]
fn equal_scalar_streams_with_invalid_call_or_flow_endpoints_are_diagnostic_only() {
    use atto_index::parity::compare_source_bound;
    use serde_json::{json,Value};
    let source = read("pay.atto");
    let left = read("pay.rs.jsonl");
    let right = read("pay.java.jsonl");
    for mutation in 0..8 {
        let mutate = |text: &str| {
            let mut rows: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            match mutation {
                0 => rows.iter_mut().find(|v| v["kind"]=="call").unwrap()["callee"] = json!("absent/1"),
                1 => rows.iter_mut().find(|v| v["kind"]=="call").unwrap()["args"] = json!([]),
                2 => rows.iter_mut().find(|v| v["kind"]=="call").unwrap()["certainty"] = json!("UNKNOWN"),
                3 => rows.iter_mut().find(|v| v["kind"]=="flow" && v["rel"]=="RETURNED_FROM").unwrap()["src"] = json!("absent/1#return"),
                4 => rows.iter_mut().find(|v| v["kind"]=="flow" && v["rel"]=="PASSED_AS").unwrap()["dst"] = json!("calculate_tax/1#param99"),
                5 => rows.iter_mut().find(|v| v["kind"]=="flow" && v["rel"]=="PASSED_AS").unwrap()["rel"] = json!("PASSED_DERIVED"),
                6 => rows.iter_mut().find(|v| v["kind"]=="flow" && v["rel"]=="COPIED_FROM").unwrap()["src"] = json!("main/0#b@0"),
                7 => rows.iter_mut().find(|v| v["kind"]=="call").unwrap()["args"][0]["reads"] = json!([]),
                _ => unreachable!(),
            }
            rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        };
        let report = compare_source_bound(&mutate(&left), &mutate(&right), source.as_bytes()).unwrap();
        assert_eq!(report["equal"], true, "{mutation}");
        assert_eq!(report["parity_candidate"], false, "{mutation}");
        assert_eq!(report["source_bound_profile_match"], false, "{mutation}");
    }
}

#[test]
fn argument_flow_multiplicity_must_match_call_inventory() {
    use atto_index::parity::compare_source_bound;
    use serde_json::Value;
    let source = read("reassign.atto");
    let left = read("reassign.rs.jsonl");
    let right = read("reassign.java.jsonl");
    assert_eq!(compare_source_bound(&left,&right,source.as_bytes()).unwrap()["source_bound_profile_match"],true);
    for duplicate in [false,true] {
        let mutate = |text: &str| {
            let mut rows: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let i = rows.iter().position(|v| v["kind"]=="flow" && v["rel"]=="PASSED_AS" && v["fn"]=="loop3/1").unwrap();
            if duplicate { let extra=rows[i].clone(); rows.insert(i,extra); }
            else { rows.remove(i); }
            rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        };
        let report=compare_source_bound(&mutate(&left),&mutate(&right),source.as_bytes()).unwrap();
        assert_eq!(report["equal"],true);
        assert_eq!(report["source_bound_profile_match"],false);
    }
}
