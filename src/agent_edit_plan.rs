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
