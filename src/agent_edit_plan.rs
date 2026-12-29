//! Pure single-unit repair proposal; no filesystem or semantic edit authority.
use crate::{err, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_REQUEST: usize = 512 * 1024;
const MAX_SOURCE: usize = 64 * 1024;

fn fields(value: &Value, keys: &[&str]) -> Result<()> {
    let obj = value.as_object().ok_or("expected edit object")?;
    if obj.len() != keys.len() || keys.iter().any(|k| !obj.contains_key(*k)) {
        return Err("unexpected or missing edit fields".into());
    }
    Ok(())
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn offset(value: &Value, source: &str) -> Result<usize> {
    let n = value.as_u64().ok_or("expected nonnegative byte offset")?;
    if n > source.len() as u64 || !source.is_char_boundary(n as usize) {
        return Err("invalid UTF-8 byte offset".into());
    }
    let n = n as usize;
    if n > 0 && n < source.len() && source.as_bytes()[n-1] == b'\r' && source.as_bytes()[n] == b'\n' {
        return Err("offset splits CRLF".into());
    }
    Ok(n)
}

pub fn preview(request: &Value) -> Result<Value> {
    fields(request, &["diagnostic", "edits"])?;
    if serde_json::to_vec(request).map_err(err)?.len() > MAX_REQUEST {
        return Err("edit request exceeds 512 KiB".into());
    }
    let diagnostic = &request["diagnostic"];
    let inspected = crate::agent_diagnostics::inspect(diagnostic)?;
    if inspected["outcome"] != "rejected" {
        return Err("repair preview requires declared rejection".into());
    }
    let source = diagnostic["source"].as_str().ok_or("expected source")?;
    let edits = request["edits"].as_array().ok_or("expected edit array")?;
    if edits.is_empty() || edits.len() > 64 {
        return Err("edit count outside 1..64".into());
    }
    let mut ordered = Vec::with_capacity(edits.len());
    for edit in edits {
        fields(edit, &["start_byte", "end_byte", "expected_text", "replacement"])?;
        let start = offset(&edit["start_byte"], source)?;
        let end = offset(&edit["end_byte"], source)?;
        let expected = edit["expected_text"].as_str().ok_or("expected original text")?;
        let replacement = edit["replacement"].as_str().ok_or("expected replacement text")?;
        if start > end || &source[start..end] != expected || expected == replacement {
            return Err("stale, reversed, or no-op edit".into());
        }
        if replacement.len() > MAX_SOURCE || replacement.contains('\0') {
            return Err("invalid replacement".into());
        }
        ordered.push((start, end, expected, replacement));
    }
    ordered.sort_unstable_by_key(|e| (e.0, e.1));
    for pair in ordered.windows(2) {
        if pair[0].1 > pair[1].0 || pair[0].0 == pair[1].0
            || (pair[0].1 == pair[1].0 && pair[1].0 == pair[1].1)
        {
            return Err("overlapping or ambiguous edit ranges".into());
        }
    }
    let mut len = source.len();
    for &(start,end,_,replacement) in &ordered {
        len = len.checked_sub(end-start).and_then(|n| n.checked_add(replacement.len())).ok_or("edit size overflow")?;
    }
    if len > MAX_SOURCE { return Err("proposed source exceeds 64 KiB".into()); }
    let mut result = String::with_capacity(len);
    let mut cursor = 0;
    let mut normalized = Vec::new();
    for (start,end,expected,replacement) in ordered {
        result.push_str(&source[cursor..start]);
        result.push_str(replacement);
        cursor = end;
        normalized.push(json!([start,end,expected,replacement]));
    }
    result.push_str(&source[cursor..]);
    if result == source { return Err("combined edits make no change".into()); }
    let original = hash(source.as_bytes());
    let proposed = hash(result.as_bytes());
    // Value object keys are sorted by the existing serde_json configuration.
    let identity = json!(["atto-agent-edit-preview-v1", inspected["compiler_identity"],
        inspected["diagnostic_schema"], inspected["diagnostics"], original, proposed, normalized]);
    let plan = hash(&serde_json::to_vec(&identity).map_err(err)?);
    Ok(json!({
        "schema":"atto-agent-edit-preview-v1","plan_sha256":plan,
        "original_sha256":original,"proposed_sha256":proposed,
        "unit":inspected["compiler_identity"]["unit"],"edits":normalized,"proposed_source":result,
        "applicability":"UNVERIFIED_PROPOSAL","requires_compiler_recheck":true,
        "requires_independent_test_evidence":true,"requires_explicit_apply_authorization":true,
        "can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false,"compliance":"NOT_VERIFIED",
        "scope":"single-unit byte-bound preview only; no semantic correctness or symbol resolution claim"
    }))
}

pub fn preview_json(input: &str) -> Result<Value> {
    if input.len() > MAX_REQUEST { return Err("edit request exceeds 512 KiB".into()); }
    preview(&crate::strict_json::parse(input).map_err(err)?)
}


/// Correlate a declared two-compile receipt with the exact recomputed proposal.
/// The producer is not authenticated and this function never invokes a compiler.
pub fn recheck(request: &Value) -> Result<Value> {
    fields(request, &["preview_request", "expected_plan_sha256", "receipt"])?;
    if serde_json::to_vec(request).map_err(err)?.len() > MAX_REQUEST {
        return Err("recheck request exceeds 512 KiB".into());
    }
    let proposal = &request["preview_request"];
    let plan = preview(proposal)?;
    let original = &proposal["diagnostic"];
    let receipt = &request["receipt"];
    fields(receipt, &["schema","mode","plan_sha256","before","after","profile_compliance"])?;
    if receipt["schema"] != "atto-compiler-repair-recheck-v1"
        || receipt["mode"] != "closed-browser-posix-v1"
        || receipt["profile_compliance"] != "NOT_VERIFIED"
        || request["expected_plan_sha256"] != plan["plan_sha256"]
        || receipt["plan_sha256"] != plan["plan_sha256"]
    {
        return Err("recheck schema, mode, plan or compliance mismatch".into());
    }
    if original["report"]["schema"] != "atto-compiler-diagnostics-v2"
        || receipt["before"] != original["report"]
        || receipt["after"]["schema"] != "atto-compiler-diagnostics-v2"
    {
        return Err("original v2 diagnostic replay mismatch".into());
    }
    // Never derive expected candidate identity from the submitted after report.
    let mut expected = original["expected"].clone();
    expected["source_sha256"] = plan["proposed_sha256"].clone();
    let after = crate::agent_diagnostics::inspect(&json!({
        "expected":expected,
        "source":plan["proposed_source"],
        "report":receipt["after"]
    }))?;
    let state = if after["outcome"] == "accepted" {
        "DECLARED_ACCEPTED"
    } else {
        "DECLARED_REJECTED"
    };
    let receipt_sha256 = hash(&serde_json::to_vec(receipt).map_err(err)?);
    Ok(json!({
        "schema":"atto-agent-repair-recheck-v1",
        "state":state,
        "plan_sha256":plan["plan_sha256"],
        "original_sha256":plan["original_sha256"],
        "proposed_sha256":plan["proposed_sha256"],
        "receipt_sha256":receipt_sha256,
        "mode":receipt["mode"],
        "compiler_identity":after["compiler_identity"],
        "diagnostics":after["diagnostics"],
        "original_rejection_replayed":true,
        "producer_authenticated":false,
        "execution_independently_verified":false,
        "requires_independent_test_evidence":true,
        "requires_fresh_source_cas":true,
        "requires_explicit_apply_authorization":true,
        "can_apply_fixes":false,
        "can_skip_tests":false,
        "merge_eligible":false,
        "compliance":"NOT_VERIFIED",
        "scope":"declared two-compile receipt correlation only; not authenticated execution, semantic equivalence or authorization"
    }))
}

pub fn recheck_json(input: &str) -> Result<Value> {
    if input.len() > MAX_REQUEST { return Err("recheck request exceeds 512 KiB".into()); }
    recheck(&crate::strict_json::parse(input).map_err(err)?)
}


/// Correlate a separately obtained local execution observation. A JSON document
/// does not prove that its claimed observer actually ran. Never upgrade authority.
pub fn correlate_observation(request: &Value) -> Result<Value> {
    fields(request, &["recheck_request", "expected", "observation"])?;
    if serde_json::to_vec(request).map_err(err)?.len() > MAX_REQUEST {
        return Err("observation request exceeds 512 KiB".into());
    }
    let base = &request["recheck_request"];
    let result = recheck(base)?;
    let expected = &request["expected"];
    let obs = &request["observation"];
    fields(expected, &["compiler_sha256","config_sha256","observation_sha256"])?;
    fields(obs, &["schema","state","compiler_sha256","config_sha256","config",
        "plan_sha256","original_sha256","proposed_sha256","exit_code","receipt_sha256",
        "receipt","stdout_sha256","stderr_sha256","producer_authenticated","portable_attestation",
        "compliance","can_apply_fixes","can_skip_tests","merge_eligible"])?;
    fn hex(value: &Value) -> Result<()> {
        let s = value.as_str().ok_or("expected digest string")?;
        if s.len()!=64 || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || s.bytes().all(|b| b==b'0') { return Err("invalid observation digest".into()); }
        Ok(())
    }
    for key in ["compiler_sha256","config_sha256","observation_sha256"] { hex(&expected[key])?; }
    for key in ["stdout_sha256","stderr_sha256"] { hex(&obs[key])?; }
    let config = json!({"mode":"closed-browser-posix-v1","environment":{"LC_ALL":"C","TZ":"UTC"},
        "timeout_seconds":30,"output_limit_bytes":131072,"source_limit_bytes":65536});
    let config_sha = hash(&serde_json::to_vec(&config).map_err(err)?);
    let observation_sha = hash(&serde_json::to_vec(obs).map_err(err)?);
    if obs["schema"]!="atto-observed-repair-execution-v1"
        || obs["compiler_sha256"]!=expected["compiler_sha256"]
        || obs["config"]!=config
        || obs["config_sha256"]!=config_sha.as_str()
        || expected["config_sha256"]!=config_sha.as_str()
        || expected["observation_sha256"]!=observation_sha.as_str()
        || obs["receipt"]!=base["receipt"]
        || obs["compliance"]!="NOT_VERIFIED"
    {
        return Err("observation identity, config, receipt or compliance mismatch".into());
    }
    for key in ["plan_sha256","original_sha256","proposed_sha256","receipt_sha256"] {
        if obs[key]!=result[key] { return Err("observation candidate mismatch".into()); }
    }
    for key in ["producer_authenticated","portable_attestation","can_apply_fixes","can_skip_tests","merge_eligible"] {
        if obs[key]!=false { return Err("unsupported observation authority".into()); }
    }
    let (state, code) = if result["state"]=="DECLARED_ACCEPTED" {
        ("OBSERVED_ACCEPTED",0)
    } else {
        ("OBSERVED_REJECTED",1)
    };
    if obs["state"]!=state || obs["exit_code"].as_i64()!=Some(code) {
        return Err("observation exit status mismatch".into());
    }
    Ok(json!({"schema":"atto-agent-observation-correlation-v1",
        "state":"DECLARED_OBSERVATION_MATCH","declared_execution_outcome":state,
        "observation_sha256":observation_sha,"compiler_sha256":expected["compiler_sha256"],
        "config_sha256":config_sha,"plan_sha256":result["plan_sha256"],
        "original_sha256":result["original_sha256"],"proposed_sha256":result["proposed_sha256"],
        "receipt_sha256":result["receipt_sha256"],"producer_authenticated":false,
        "execution_independently_verified":false,"compliance":"NOT_VERIFIED",
        "requires_independent_test_evidence":true,"requires_fresh_source_cas":true,
        "requires_explicit_apply_authorization":true,"can_apply_fixes":false,
        "can_skip_tests":false,"merge_eligible":false,
        "scope":"canonical observation document and separately expected digest correlation; not a signed attestation or proof of execution"}))
}

pub fn correlate_observation_json(input: &str) -> Result<Value> {
    if input.len() > MAX_REQUEST { return Err("observation request exceeds 512 KiB".into()); }
    correlate_observation(&crate::strict_json::parse(input).map_err(err)?)
}
