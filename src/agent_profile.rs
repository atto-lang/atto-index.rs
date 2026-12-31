//! Versioned, read-only discovery catalog; not a compliance evaluator.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const CATALOG: &str = include_str!("../schema/agent-profile-v1.json");
const CATALOG_SHA256: &str = "28eaedc6812426e603c4d56d79725db76003a91550cb25a8349a4951b36ea3ef";

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn checked_catalog(bytes: &str) -> crate::Result<Value> {
    if digest(bytes.as_bytes()) != CATALOG_SHA256 {
        return Err("embedded agent profile digest mismatch".into());
    }
    crate::strict_json::parse(bytes).map_err(crate::err)
}

pub fn catalog() -> crate::Result<Value> {
    let contract = checked_catalog(CATALOG)?;
    Ok(json!({
        "contract": contract,
        "spec_commit": "03e516b78ffd37be957604fb74b1821e914e243e",
        "spec_blob": "dec788e64dc9d439a981fe08597daa3a71cddb6f",
        "catalog_sha256": CATALOG_SHA256,
        "compliance": "NOT_VERIFIED",
        "scope": "catalog_only",
        "note": "Requested defaults and discovery routes are not compiler or test evidence."
    }))
}

/// Validate an already-extracted [agent] table as an ordered list of pairs.
/// A list retains duplicate keys; a JSON object would silently collapse them.
/// This does not parse TOML or attest that a workspace used these settings.
pub fn validate(entries: &Value) -> crate::Result<Value> {
    let mut report = catalog()?;
    let defaults = report["contract"]["agent"]
        .as_object()
        .ok_or("invalid embedded agent profile")?;
    let pairs = entries.as_array().ok_or("expected array of [key, boolean] pairs")?;
    if pairs.len() > defaults.len() {
        return Err("too many agent profile entries".into());
    }
    let mut settings = serde_json::Map::new();
    for entry in pairs {
        let pair = entry.as_array().ok_or("expected [key, boolean] pair")?;
        if pair.len() != 2 {
            return Err("expected exactly two elements per entry".into());
        }
        let key = pair[0].as_str().ok_or("agent key must be a string")?;
        if !defaults.contains_key(key) {
            return Err("unknown agent profile key".into());
        }
        let enabled = pair[1].as_bool().ok_or("agent switch must be boolean")?;
        if settings.insert(key.to_owned(), json!(enabled)).is_some() {
            return Err(format!("duplicate agent profile key: {key}"));
        }
    }
    for key in defaults.keys() {
        if !settings.contains_key(key) {
            return Err(format!("missing agent profile key: {key}"));
        }
    }
    let disabled: Vec<String> = settings
        .iter()
        .filter(|(_, enabled)| enabled.as_bool() == Some(false))
        .map(|(key, _)| key.clone())
        .collect();
    // Canonical digest independent of entry order or JSON object ordering.
    let sorted: std::collections::BTreeMap<_, _> = settings.iter().collect();
    let canonical: Vec<_> = sorted.into_iter().collect();
    let encoded = serde_json::to_vec(&("atto-agent-settings-v1", CATALOG_SHA256, canonical))
        .map_err(crate::err)?;
    report["settings_sha256"] = json!(digest(&encoded));
    report["scope"] = json!("configuration_only");
    report["configuration"] = json!(if disabled.is_empty() {
        "STRICT"
    } else {
        "CUSTOM"
    });
    report["settings"] = json!(settings);
    report["disabled"] = json!(disabled);
    report["note"] = json!("Configuration shape only; no compiler, workspace, or test evidence. False never waives core language safety.");
    Ok(report)
}

/// Bounded CLI transport for the pair list.
pub fn validate_json(input: &str) -> crate::Result<Value> {
    if input.len() > 8192 {
        return Err("agent configuration exceeds 8 KiB".into());
    }
    let entries = crate::strict_json::parse(input).map_err(crate::err)?;
    validate(&entries)
}

// Standalone pilot transport: validates declared facts, not the truth of
// compiler claims. Deliberately not part of facts-v1 ingestion or edit APIs.
pub fn inspect_return_clauses_json(input: &str) -> crate::Result<Value> {
    if input.len() > 512 * 1024 {
        return Err("return-clause request exceeds 512 KiB".into());
    }
    let request = crate::strict_json::parse(input).map_err(crate::err)?;
    inspect_return_clauses(&request)
}

pub fn inspect_return_clauses(request: &Value) -> crate::Result<Value> {
    fn fields(v: &Value, keys: &[&str]) -> crate::Result<()> {
        let o = v.as_object().ok_or("expected return-clause object")?;
        if o.len() != keys.len() || keys.iter().any(|k| !o.contains_key(*k)) {
            return Err("unexpected or missing return-clause fields".into());
        }
        Ok(())
    }
    fn id(v: &Value) -> crate::Result<&str> {
        let s = v.as_str().ok_or("expected identity string")?;
        if s.is_empty() || s.len() > 512 || s.chars().any(char::is_control) {
            return Err("invalid return-clause identity".into());
        }
        Ok(s)
    }
    fn span(v: &Value, source: &str) -> crate::Result<(usize, usize)> {
        fields(v, &["start", "end"])?;
        let start = v["start"].as_u64().filter(|n| *n <= source.len() as u64)
            .ok_or("invalid span start")? as usize;
        let end = v["end"].as_u64().filter(|n| *n <= source.len() as u64)
            .ok_or("invalid span end")? as usize;
        if start >= end || !source.is_char_boundary(start) || !source.is_char_boundary(end) {
            return Err("invalid UTF-8 span boundary".into());
        }
        Ok((start, end))
    }
    fn hash(v: &Value) -> crate::Result<&str> {
        let s = id(v)?;
        if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || s.bytes().all(|b| b == b'0') {
            return Err("invalid SHA-256 identity".into());
        }
        Ok(s)
    }
    fields(request, &["expected", "source", "report"])?;
    let source = request["source"].as_str().ok_or("expected UTF-8 source")?;
    if source.len() > 64 * 1024 || serde_json::to_vec(request).map_err(crate::err)?.len() > 512 * 1024 {
        return Err("return-clause request exceeds budget".into());
    }
    let expected = &request["expected"];
    let report = &request["report"];
    let identity = ["unit", "source_sha256", "compiler", "compiler_git_sha", "config_sha256", "snapshot_sha256"];
    fields(expected, &identity)?;
    fields(report, &["schema", "identity", "outcome", "facts"])?;
    if report["schema"] != "atto-return-clause-facts-pilot-v1"
        || report["identity"] != *expected || report["outcome"] != "accepted" {
        return Err("unsupported schema, outcome or declared identity mismatch".into());
    }
    let unit = id(&expected["unit"])?;
    if unit.contains(':') || unit.contains('\\') || unit.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
        return Err("invalid logical source unit".into());
    }
    id(&expected["compiler"])?;
    let revision = id(&expected["compiler_git_sha"])?;
    if ![40, 64].contains(&revision.len()) || !revision.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || revision.bytes().all(|b| b == b'0') {
        return Err("invalid compiler revision".into());
    }
    hash(&expected["config_sha256"])?;
    hash(&expected["snapshot_sha256"])?;
    if hash(&expected["source_sha256"])? != digest(source.as_bytes()) {
        return Err("stale source digest".into());
    }
    let facts = report["facts"].as_array().ok_or("expected return-clause facts array")?;
    if facts.len() > 512 { return Err("too many return-clause facts".into()); }
    let mut owners = std::collections::BTreeSet::new();
    let mut clauses = std::collections::BTreeSet::new();
    for fact in facts {
        fields(fact, &["owner_id", "owner_kind", "declared_type_id", "resolved_type_id",
            "spelling", "clause_span", "body_span", "return_destination", "carrier_type_id",
            "effects", "ownership"])?;
        let owner = id(&fact["owner_id"])?;
        if !owners.insert(owner) { return Err("duplicate owner identity".into()); }
        let kind = id(&fact["owner_kind"])?;
        let destination = match kind {
            "callable" | "lambda" => "CALLABLE_RETURN",
            "match_arm" | "switch_arm" | "select_arm" => "ARM_RESULT",
            _ => return Err("unsupported return-clause owner kind".into()),
        };
        if fact["return_destination"] != destination {
            return Err("inconsistent return destination kind".into());
        }
        let body = span(&fact["body_span"], source)?;
        let spelling = id(&fact["spelling"])?;
        // The Rust named-root producer has a documented unit-bound key
        // encoding. Validate its namespace, not the existence of a callable.
        let rust_named_root = expected["compiler"] == "atto-rs" && kind == "callable"
            && matches!(spelling, "colon" | "named-arrow" | "named-infer-colon" | "named-infer-arrow");
        if rust_named_root {
            use std::fmt::Write as _;
            let mut prefix = String::from("unit:");
            for b in unit.bytes() { write!(prefix, "{b:02x}").map_err(crate::err)?; }
            prefix.push_str("/fn/");
            let suffix = owner.strip_prefix(prefix.as_str()).ok_or("cross-unit callable owner")?;
            if suffix.is_empty() || suffix.len() % 2 != 0
                || !suffix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return Err("invalid Rust callable owner key".into());
            }
        }
        if spelling == "inferred" {
            if kind == "callable" { return Err("named callable requires an explicit result clause".into()); }
            if !fact["clause_span"].is_null() || !fact["declared_type_id"].is_null() {
                return Err("inferred result must have no declared clause".into());
            }
        } else {
            if !["colon", "fat-arrow", "grouped-colon", "grouped-fat", "leading-angle",
                "leading-group", "legacy-block", "postfix-ascription", "prefix-angle", "prefix-bullet", "named-arrow", "named-infer-colon", "named-infer-arrow"]
                .contains(&spelling) {
                return Err("unsupported result spelling".into());
            }
            let named_infer = matches!(spelling, "named-infer-colon" | "named-infer-arrow");
            if (spelling == "named-arrow" || named_infer) && kind != "callable" {
                return Err("named result spelling requires callable owner".into());
            }
            if named_infer {
                if !fact["declared_type_id"].is_null() {
                    return Err("explicit infer cannot declare a concrete type".into());
                }
                id(&fact["resolved_type_id"])?;
            } else { id(&fact["declared_type_id"])?; }
            let clause = span(&fact["clause_span"], source)?;
            if rust_named_root {
                // The known producer's narrow literal scalar profile has
                // stronger structural invariants than the generic pilot.
                // This is consistency checking, not token parsing or proof.
                let resolved = match fact["resolved_type_id"].as_str() {
                    Some("type:int") => "int",
                    Some("type:bool") => "bool",
                    _ => return Err("unsupported Rust root result type".into()),
                };
                if !named_infer && fact["declared_type_id"] != fact["resolved_type_id"] {
                    return Err("Rust root declared and resolved type mismatch".into());
                }
                let marker = if matches!(spelling, "colon" | "named-infer-colon") { ":" } else { "->" };
                let written = if named_infer { "infer" } else { resolved };
                let clause_text = &source[clause.0..clause.1];
                let body_text = &source[body.0..body.1];
                if clause_text.len() < marker.len() + written.len()
                    || !clause_text.starts_with(marker) || !clause_text.ends_with(written)
                    || !body_text.starts_with('{') || !body_text.ends_with('}') {
                    return Err("Rust root clause or body boundary inconsistent with report".into());
                }
            }
            if !clauses.insert(clause) || (if spelling == "postfix-ascription" {
                clause.0 < body.1
            } else { clause.1 > body.0 }) {
                return Err("duplicate clause or wrong body-relative span".into());
            }
        }
        // Unknown is explicit null; never guess a type from syntax.
        if !fact["resolved_type_id"].is_null() { id(&fact["resolved_type_id"])?; }
        if kind == "select_arm" {
            // The producer declares the outer carrier separately from its
            // payload; this inspector cannot establish the type relationship.
            if !fact["carrier_type_id"].is_null() { id(&fact["carrier_type_id"])?; }
        } else if !fact["carrier_type_id"].is_null() {
            return Err("carrier metadata outside select arm".into());
        }
        // Until fact-ID joins against the accepted index exist, require gaps.
        if fact["effects"] != "UNKNOWN" || fact["ownership"] != "UNKNOWN" {
            return Err("unbound effect or ownership claims".into());
        }
    }
    // This digest binds the normalized JSON value, not the producer's
    // original wire bytes or an authenticated compiler observation.
    let report_value_sha256 = digest(&serde_json::to_vec(report).map_err(crate::err)?);
    Ok(json!({
        "schema":"atto-return-clause-inspection-pilot-v1",
        "binding":"DECLARED_SOURCE_MATCH",
        "declared_identity":expected,
        "report_value_sha256":report_value_sha256,
        "fact_count":facts.len(),
        "compliance":"NOT_VERIFIED",
        "producer_authenticated":false,
        "can_apply_edits":false,
        "can_skip_tests":false,
        "merge_eligible":false,
        "scope":"declared identity and source-span shape only"
    }))
}

/// Shared database-free tool dispatcher. No compiler refresh or source access.
pub fn discovery_tool(name: &str, args: &Value) -> Option<crate::Result<Value>> {
    match name {
        "atto_index_agent_scalar_call_footprint" => Some(crate::agent_scalar_rewrite::correlate_footprint(args)),
        "atto_index_agent_scalar_runtime" => Some(crate::agent_scalar_rewrite::correlate_runtime(args)),
        "atto_index_agent_scalar_rewrite" => Some(crate::agent_scalar_rewrite::correlate(args)),
        "atto_index_agent_edit_observation" => Some(crate::agent_edit_plan::correlate_observation(args)),
        "atto_index_agent_edit_recheck" => Some(crate::agent_edit_plan::recheck(args)),
        "atto_index_agent_edit_preview" => Some(crate::agent_edit_plan::preview(args)),
        "atto_index_agent_return_clauses" => Some(inspect_return_clauses(args)),
        "atto_index_diagnostic_explain" => Some(crate::diagnostic_bank::explain(args)),
        "atto_index_diagnostic_editor" => Some(crate::diagnostic_editor::project(args)),
        "atto_index_agent_diagnostics" => Some(crate::agent_diagnostics::inspect(args)),
        "atto_index_agent_profile" => Some(if args.as_object().map(|o| o.len()) == Some(0) {
            catalog()
        } else {
            Err("agent profile catalog takes no arguments".into())
        }),
        "atto_index_agent_validate" => Some(
            if args.as_object().map(|o| o.len()) == Some(1) {
                match args.get("entries") {
                    Some(entries) => validate(entries),
                    None => Err("expected entries".into()),
                }
            } else {
                Err("expected only entries".into())
            },
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn return_clause_request() -> Value {
        let source = "|| -> 42 as <int> // é";
        let identity = json!({
            "unit":"src/main.atto", "source_sha256":digest(source.as_bytes()),
            "compiler":"atto-rs", "compiler_git_sha":"a".repeat(40),
            "config_sha256":"b".repeat(64), "snapshot_sha256":"c".repeat(64)
        });
        json!({
            "expected":identity.clone(), "source":source,
            "report":{"schema":"atto-return-clause-facts-pilot-v1","identity":identity,
                "outcome":"accepted","facts":[{
                    "owner_id":"lambda:1", "owner_kind":"lambda",
                    "declared_type_id":"type:int", "resolved_type_id":"type:int",
                    "spelling":"postfix-ascription", "clause_span":{"start":9,"end":17},
                    "body_span":{"start":6,"end":8}, "return_destination":"CALLABLE_RETURN",
                    "carrier_type_id":null, "effects":"UNKNOWN","ownership":"UNKNOWN"
                }]}
        })
    }

    #[test]
    fn return_clause_inspector_does_not_grant_semantic_authority() {
        let request = return_clause_request();
        let output = inspect_return_clauses(&request).unwrap();
        assert_eq!(output["fact_count"], 1);
        assert_eq!(output["declared_identity"], request["expected"]);
        assert_eq!(output["report_value_sha256"],
            digest(&serde_json::to_vec(&request["report"]).unwrap()));
        assert_eq!(output["compliance"], "NOT_VERIFIED");
        for key in ["producer_authenticated","can_apply_edits","can_skip_tests","merge_eligible"] {
            assert_eq!(output[key], false);
        }
        assert_eq!(inspect_return_clauses_json(&request.to_string()).unwrap(), output);
        let mut inferred = request.clone();
        let f = &mut inferred["report"]["facts"][0];
        f["spelling"] = json!("inferred");
        f["clause_span"] = Value::Null;
        f["declared_type_id"] = Value::Null;
        f["resolved_type_id"] = Value::Null;
        let inferred_output = inspect_return_clauses(&inferred).unwrap();
        assert_ne!(inferred_output["report_value_sha256"], output["report_value_sha256"]);
        assert_eq!(inferred_output["declared_identity"], output["declared_identity"]);
    }

    #[test]
    fn named_arrow_pilot_preserves_distinct_callable_spelling() {
        let mut request = return_clause_request();
        let source = "pub fnc main() -> int { return 42; }";
        request["source"] = json!(source);
        request["expected"]["unit"] = json!("main.atto");
        request["expected"]["source_sha256"] = json!(digest(source.as_bytes()));
        request["report"]["identity"] = request["expected"].clone();
        let fact = &mut request["report"]["facts"][0];
        fact["owner_id"] = json!("unit:6d61696e2e6174746f/fn/6d61696e");
        fact["owner_kind"] = json!("callable");
        fact["spelling"] = json!("named-arrow");
        fact["clause_span"] = json!({"start":15,"end":21});
        fact["body_span"] = json!({"start":22,"end":36});
        assert!(inspect_return_clauses(&request).is_ok());
        let mut cross_unit = request.clone();
        cross_unit["report"]["facts"][0]["owner_id"] = json!("unit:6f746865722e6174746f/fn/6d61696e");
        assert!(inspect_return_clauses(&cross_unit).is_err());
        let mut malformed = request.clone();
        malformed["report"]["facts"][0]["owner_id"] = json!("unit:6d61696e2e6174746f/fn/xyz");
        assert!(inspect_return_clauses(&malformed).is_err());
        for (field, value) in [
            ("resolved_type_id", json!("type:bool")),
            ("resolved_type_id", Value::Null),
            ("declared_type_id", json!("type:bool")),
            ("clause_span", json!({"start":16,"end":21})),
            ("body_span", json!({"start":23,"end":36})),
        ] {
            let mut bad = request.clone();
            bad["report"]["facts"][0][field] = value;
            assert!(inspect_return_clauses(&bad).is_err(), "{field}");
        }
        request["report"]["facts"][0]["owner_kind"] = json!("lambda");
        assert!(inspect_return_clauses(&request).is_err());
    }

    #[test]
    fn named_infer_distinguishes_explicit_clause_from_absent_annotation() {
        for (marker, spelling) in [(":", "named-infer-colon"), ("->", "named-infer-arrow")] {
            let source = format!("pub fnc main() {marker} infer {{ return 42; }}");
            let mut request = return_clause_request();
            request["source"] = json!(source);
            request["expected"]["unit"] = json!("main.atto");
            request["expected"]["source_sha256"] = json!(digest(source.as_bytes()));
            request["report"]["identity"] = request["expected"].clone();
            let start = source.find(marker).unwrap();
            let end = source.find("infer").unwrap() + "infer".len();
            let bs = source.find('{').unwrap();
            let fact = &mut request["report"]["facts"][0];
            fact["owner_id"] = json!("unit:6d61696e2e6174746f/fn/6d61696e");
            fact["owner_kind"] = json!("callable");
            fact["spelling"] = json!(spelling);
            fact["declared_type_id"] = Value::Null;
            fact["clause_span"] = json!({"start":start,"end":end});
            fact["body_span"] = json!({"start":bs,"end":source.len()});
            assert!(inspect_return_clauses(&request).is_ok());
            for (key, value) in [
                ("declared_type_id", json!("type:int")),
                ("resolved_type_id", Value::Null),
                ("owner_kind", json!("lambda")),
                ("clause_span", Value::Null),
            ] {
                let mut bad = request.clone();
                bad["report"]["facts"][0][key] = value;
                assert!(inspect_return_clauses(&bad).is_err(), "{key}");
            }
            let mut absent = request.clone();
            absent["report"]["facts"][0]["spelling"] = json!("inferred");
            absent["report"]["facts"][0]["clause_span"] = Value::Null;
            assert!(inspect_return_clauses(&absent).is_err());
        }
    }

    #[test]
    fn return_clause_inspector_denies_identity_span_and_authority_mutations() {
        let original = return_clause_request();
        for (key, value) in [
            ("owner_kind", json!("do_match")),
            ("return_destination", json!("ARM_RESULT")),
            ("carrier_type_id", json!("Future<int>")),
            ("effects", json!(["forged"])),
            ("ownership", json!("PASS")),
            ("spelling", json!("unapproved")),
            ("clause_span", json!({"start":0,"end":2})),
            ("clause_span", json!({"start":21,"end":22})),
            ("body_span", json!({"start":8,"end":6})),
            ("declared_type_id", Value::Null),
        ] {
            let mut changed = original.clone();
            changed["report"]["facts"][0][key] = value;
            assert!(inspect_return_clauses(&changed).is_err(), "{key}");
        }
        let mut duplicate = original.clone();
        let fact = duplicate["report"]["facts"][0].clone();
        duplicate["report"]["facts"].as_array_mut().unwrap().push(fact);
        assert!(inspect_return_clauses(&duplicate).is_err());
        let mut stale = original.clone();
        stale["source"] = json!("changed");
        assert!(inspect_return_clauses(&stale).is_err());
        let mut wrong = original.clone();
        wrong["report"]["identity"]["snapshot_sha256"] = json!("d".repeat(64));
        assert!(inspect_return_clauses(&wrong).is_err());
        let mut rejected = original.clone();
        rejected["report"]["outcome"] = json!("rejected");
        assert!(inspect_return_clauses(&rejected).is_err());
        assert!(inspect_return_clauses_json(r#"{"expected":{},"expected":{}}"#).is_err());
        assert!(inspect_return_clauses_json(&" ".repeat(512 * 1024 + 1)).is_err());
    }

    fn entries() -> Vec<Value> {
        catalog().unwrap()["contract"]["agent"]
            .as_object()
            .unwrap()
            .keys()
            .map(|key| json!([key, true]))
            .collect()
    }

    #[test]
    fn every_boolean_configuration_is_classified_without_qualification() {
        let keys = entries();
        let mut digests = std::collections::HashSet::new();
        for mask in 0u16..(1u16 << keys.len()) {
            let mut configured = keys.clone();
            for (i, entry) in configured.iter_mut().enumerate() {
                entry[1] = json!(mask & (1u16 << i) == 0);
            }
            let report = validate(&json!(configured)).unwrap();
            assert_eq!(report["configuration"], if mask == 0 { "STRICT" } else { "CUSTOM" });
            assert_eq!(report["disabled"].as_array().unwrap().len(), mask.count_ones() as usize);
            assert_eq!(report["compliance"], "NOT_VERIFIED");
            assert_eq!(report["scope"], "configuration_only");
            assert!(digests.insert(report["settings_sha256"].as_str().unwrap().to_owned()));
        }
    }

    #[test]
    fn reject_malformed_duplicate_unknown_and_missing_entries() {
        let all = entries();
        assert!(validate(&json!({"canonical_imports": true})).is_err());
        assert!(validate(&json!(all[..9])).is_err());
        for i in 0..all.len() {
            let mut wrong = all.clone();
            wrong[i][0] = json!("unknown");
            assert!(validate(&json!(wrong)).is_err());
            let mut duplicate = all.clone();
            duplicate[i] = all[(i + 1) % all.len()].clone();
            assert!(validate(&json!(duplicate)).is_err());
            for value in [json!(1), json!("true"), Value::Null, json!([]), json!({})] {
                let mut wrong = all.clone();
                wrong[i][1] = value;
                assert!(validate(&json!(wrong)).is_err());
            }
        }
        let mut extra = all.clone();
        extra.push(all[0].clone());
        assert!(validate(&json!(extra)).is_err());
        for input in ["[[]]", "[[true,true]]", "[[\"x\",true,false]]", "null", "{", "[null]"] {
            assert!(validate_json(input).is_err());
        }
        assert!(validate_json(&" ".repeat(8193)).is_err());
        let mut reversed = all.clone();
        reversed.reverse();
        assert_eq!(validate(&json!(all)).unwrap(), validate(&json!(reversed)).unwrap());
    }

    #[test]
    fn catalog_integrity_rejects_even_whitespace_drift() {
        assert!(checked_catalog(CATALOG).is_ok());
        assert!(checked_catalog(&format!("{CATALOG} ")).is_err());
        assert!(checked_catalog(&CATALOG.replace("true", "false")).is_err());
        assert!(checked_catalog("").is_err());
        assert_eq!(catalog().unwrap()["catalog_sha256"], CATALOG_SHA256);
    }

    #[test]
    fn exact_strict_defaults_and_discovery_routes() {
        let result = catalog().unwrap();
        assert_eq!(result["compliance"], "NOT_VERIFIED");
        assert_eq!(result["scope"], "catalog_only");
        let contract = &result["contract"];
        assert_eq!(contract["schema"], "atto-agent-profile-v1");
        assert_eq!(contract["status"], "TARGET");
        let defaults = contract["agent"].as_object().unwrap();
        let keys = [
            "canonical_imports",
            "canonical_names",
            "explicit_public_types",
            "exhaustive_matches",
            "checked_arithmetic",
            "strict_ownership",
            "explicit_effects",
            "structured_diagnostics",
            "require_test_evidence",
            "semantic_editing",
        ];
        assert_eq!(defaults.len(), keys.len());
        let rules = contract["rules"].as_array().unwrap();
        assert_eq!(rules.len(), keys.len());
        let tools = crate::mcp::tools();
        for key in keys {
            assert_eq!(defaults[key], true);
            let matching: Vec<_> = rules.iter().filter(|r| r["key"] == key).collect();
            assert_eq!(matching.len(), 1);
            let rule = matching[0];
            assert!(!rule["authority"].as_str().unwrap().is_empty());
            assert!(!rule["requirement"].as_str().unwrap().is_empty());
            for route in rule["index_tools"].as_array().unwrap() {
                assert!(tools.as_array().unwrap().iter().any(|t| t["name"] == *route));
            }
        }
    }
}
