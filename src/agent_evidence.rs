//! Read-only correlation of independently expected identities and declared evidence.
//! No signature verifier, producer authentication, rule enforcement or merge authority.
use crate::{agent_profile, coverage, err, store::Store, Result};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

fn exact<'a>(value: &'a Value, fields: &[&str]) -> Result<&'a Map<String, Value>> {
    let obj = value.as_object().ok_or("expected evidence object")?;
    if obj.len() != fields.len() || fields.iter().any(|key| !obj.contains_key(*key)) {
        return Err("unexpected or missing evidence fields".into());
    }
    Ok(obj)
}

fn text(value: &Value) -> Result<&str> {
    let s = value.as_str().ok_or("expected evidence string")?;
    if s.is_empty() || s.len() > 512 || s.chars().any(char::is_control) {
        return Err("invalid evidence string".into());
    }
    Ok(s)
}

fn hex<'a>(value: &'a Value, lengths: &[usize]) -> Result<&'a str> {
    let s = text(value)?;
    if !lengths.contains(&s.len())
        || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || s.bytes().all(|b| b == b'0')
    {
        return Err("invalid pinned evidence identity".into());
    }
    Ok(s)
}

fn hash(value: &Value) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value).map_err(err)?)))
}

const EXPECTED: &[&str] = &[
    "catalog_sha256", "settings_sha256", "snapshot_id", "static_manifest_sha256",
    "source_tree", "compiler", "compiler_version", "compiler_git_sha",
    "compiler_sha256", "config_sha256", "artifact_sha256", "backend", "target",
];

/// Report on declared receipts for one independently pinned workspace candidate.
/// Even all matching declarations and assertion observations are NOT_VERIFIED.
pub fn assess(store: &Store, request: &Value) -> Result<Value> {
    exact(request, &["entries", "expected", "rule_receipts", "test_evidence"])?;
    if serde_json::to_vec(request).map_err(err)?.len() > 48 * 1024 {
        return Err("agent evidence request exceeds 48 KiB".into());
    }
    let configuration = agent_profile::validate(&request["entries"])?;
    let expected = &request["expected"];
    exact(expected, EXPECTED)?;
    for field in EXPECTED {
        match *field {
            "source_tree" | "compiler_git_sha" => { hex(&expected[*field], &[40, 64])?; }
            "compiler" | "compiler_version" | "backend" | "target" => { text(&expected[*field])?; }
            _ => { hex(&expected[*field], &[64])?; }
        }
    }
    for field in ["catalog_sha256", "settings_sha256"] {
        if expected[field] != configuration[field] {
            return Err("agent configuration identity mismatch".into());
        }
    }
    // Fixed field order avoids transport object-order dependence.
    let identity: Vec<_> = EXPECTED.iter().map(|k| &expected[*k]).collect();
    let context_id = hash(&json!(["atto-agent-evidence-context-v1", identity]))?;
    let rules = configuration["contract"]["rules"].as_array().ok_or("invalid rules")?;
    let authority: BTreeMap<_, _> = rules.iter().map(|r| {
        Ok((text(&r["key"])?, text(&r["authority"])?))
    }).collect::<Result<_>>()?;
    let receipts = request["rule_receipts"].as_array().ok_or("expected rule receipt array")?;
    if receipts.len() > rules.len() {
        return Err("rule receipt budget exceeded".into());
    }
    let mut by_rule = BTreeMap::new();
    for receipt in receipts {
        exact(receipt, &["rule", "authority", "context_id", "outcome", "evidence_sha256"])?;
        let rule = text(&receipt["rule"])?;
        if rule == "require_test_evidence" {
            return Err("test evidence must use the assertion inventory lane".into());
        }
        let required = authority.get(rule).ok_or("unknown receipt rule")?;
        if text(&receipt["authority"])? != *required
            || hex(&receipt["context_id"], &[64])? != context_id.as_str()
            || configuration["settings"][rule] != true
        {
            return Err("rule authority, context, or enabled-setting mismatch".into());
        }
        hex(&receipt["evidence_sha256"], &[64])?;
        if !matches!(text(&receipt["outcome"])?, "PASS" | "FAIL" | "UNKNOWN" | "NOT_EXECUTED") {
            return Err("invalid declared rule outcome".into());
        }
        if by_rule.insert(rule, receipt).is_some() {
            return Err("duplicate rule receipt".into());
        }
    }
    // A single read transaction covers the declared static snapshot and attached
    // coverage lookups; independent database files do not imply atomic publication.
    store.with_query_budget(|| store.read_snapshot(|store| {
        let (snapshot, manifest, _, _) = coverage::pr_snapshot_read(&store.conn)?;
        if expected["snapshot_id"] != snapshot.as_str()
            || expected["static_manifest_sha256"] != manifest.as_str()
        {
            return Err("stale or mismatched declared static snapshot".into());
        }
        let mismatch: bool = store.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM units WHERE compiler IS NOT ?1 OR compiler_version IS NOT ?2 OR compiler_git_sha IS NOT ?3)",
            params![text(&expected["compiler"])?, text(&expected["compiler_version"])?, text(&expected["compiler_git_sha"])?],
            |r| r.get(0),
        ).map_err(err)?;
        if mismatch {
            return Err("static compiler identity mismatch".into());
        }
        let test = if configuration["settings"]["require_test_evidence"] == true {
            assess_tests(store, &request["test_evidence"], expected, &context_id)?
        } else {
            if !request["test_evidence"].is_null() {
                return Err("disabled test rule cannot carry test evidence".into());
            }
            json!({"state":"DISABLED"})
        };
        let mut result = Vec::new();
        for (rule, owner) in &authority {
            let enabled = configuration["settings"][*rule] == true;
            let item = if *rule == "require_test_evidence" {
                json!({"rule":rule,"authority":owner,"enabled":enabled,"evidence":test,"compliance":"NOT_VERIFIED"})
            } else if let Some(receipt) = by_rule.get(rule) {
                json!({"rule":rule,"authority":owner,"enabled":enabled,
                    "state":"DECLARED_MATCH","declared_outcome":receipt["outcome"],
                    "evidence_sha256":receipt["evidence_sha256"],"compliance":"NOT_VERIFIED"})
            } else {
                json!({"rule":rule,"authority":owner,"enabled":enabled,
                    "state":if enabled {"MISSING"} else {"DISABLED"},"compliance":"NOT_VERIFIED"})
            };
            result.push(item);
        }
        Ok(json!({"schema":"atto-agent-evidence-report-v1","context_id":context_id,
            "expected":expected,"configuration":configuration["configuration"],
            "rules":result,"compliance":"NOT_VERIFIED","merge_eligible":false,
            "can_skip_tests":false,
            "scope":"declared snapshot/receipt correlation and eligible assertion observations only; expected identities must be independently obtained; producer signatures, original source/config bytes, artifact and assertion correctness are not authenticated"}))
    }))
}

fn assess_tests(store: &Store, input: &Value, expected: &Value, context: &str) -> Result<Value> {
    if input.is_null() {
        return Ok(json!({"state":"MISSING","observations":[]}));
    }
    exact(input, &["context_id", "map_id", "expected_assertions"])?;
    if hex(&input["context_id"], &[64])? != context {
        return Err("test context mismatch".into());
    }
    let map = hex(&input["map_id"], &[64])?;
    let list = input["expected_assertions"].as_array().ok_or("expected assertion inventory")?;
    if list.is_empty() || list.len() > 64 {
        return Err("empty or oversized assertion inventory".into());
    }
    let mut inventory = BTreeSet::new();
    for item in list {
        exact(item, &["test_id", "semantic_id", "contract_id"])?;
        let entry = (text(&item["test_id"])?, text(&item["semantic_id"])?, text(&item["contract_id"])?);
        if !inventory.insert(entry) {
            return Err("duplicate expected assertion".into());
        }
    }
    let version: i64 = store.conn.query_row(
        "SELECT version FROM runtime.cov_schema WHERE singleton=1", [], |r| r.get(0),
    ).map_err(err)?;
    if version != 1 {
        return Err("unsupported runtime evidence schema".into());
    }
    let row: Option<(String, String, String, Option<String>)> = store.conn.query_row(
        "SELECT backend,target,source_tree,static_manifest_sha256 FROM runtime.cov_index_maps_v1 WHERE map_id=?1",
        [map], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).optional().map_err(err)?;
    let (backend,target,tree,manifest) = row.ok_or("missing coverage map")?;
    if expected["backend"] != backend.as_str() || expected["target"] != target.as_str()
        || expected["source_tree"] != tree.as_str()
        || manifest.as_deref() != expected["static_manifest_sha256"].as_str()
    {
        return Err("coverage map candidate mismatch".into());
    }
    let mut observations = Vec::new();
    let mut all = true;
    let mut sites = store.conn.prepare(
        "SELECT ordinal,kind,file,line,column_no,covered FROM runtime.cov_index_sites_v1 WHERE map_id=?1 AND semantic_id=?2 LIMIT 2"
    ).map_err(err)?;
    let mut candidates = store.conn.prepare(include_str!("coverage_site_candidates.sql")).map_err(err)?;
    let mut query = store.conn.prepare(
        "SELECT EXISTS(SELECT 1 FROM runtime.cov_index_assertions_v1 WHERE map_id=?1 AND test_id=?2 AND ordinal=?3 AND contract_id=?4)"
    ).map_err(err)?;
    for (test_id, semantic_id, contract_id) in inventory {
        let declared = sites.query_map(params![map,semantic_id], |r| {
            Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,bool>(5)?))
        }).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        let state = match declared.as_slice() {
            [(ordinal,kind,file,line,col,covered)] if *ordinal >= 0 && *line > 0 && *col > 0 => {
                let found = candidates.query_map(params![semantic_id,file,line,col,kind], |r| {
                    Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))
                }).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
                if found.len() != 1 {
                    "UNMAPPED_OR_AMBIGUOUS"
                } else if *covered && query.query_row(params![map,test_id,ordinal,contract_id], |r| r.get::<_,bool>(0)).map_err(err)? {
                    "DECLARED_OBSERVED"
                } else {
                    "MISSING_OR_INELIGIBLE"
                }
            }
            [] => "MISSING_OR_INELIGIBLE",
            _ => "UNMAPPED_OR_AMBIGUOUS",
        };
        all &= state == "DECLARED_OBSERVED";
        observations.push(json!({"test_id":test_id,"semantic_id":semantic_id,"contract_id":contract_id,
            "state":state}));
    }
    Ok(json!({"state":if all {"DECLARED_ALL_OBSERVED"} else {"INCOMPLETE"},
        "map_id":map,"observations":observations,
        "note":"Public coverage views do not authenticate run receipts or bind compiler/config/artifact digests; observations are not independent verification."}))
}

pub fn assess_json(store: &Store, input: &str) -> Result<Value> {
    if input.len() > 48 * 1024 {
        return Err("agent evidence request exceeds 48 KiB".into());
    }
    assess(store, &crate::strict_json::parse(input).map_err(err)?)
}
