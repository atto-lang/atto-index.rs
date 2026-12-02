//! Versioned, read-only discovery catalog; not a compliance evaluator.
use serde_json::{json, Value};

pub fn catalog() -> crate::Result<Value> {
    let contract: Value =
        serde_json::from_str(include_str!("../schema/agent-profile-v1.json")).map_err(crate::err)?;
    Ok(json!({
        "contract": contract,
        "spec_commit": "03e516b78ffd37be957604fb74b1821e914e243e",
        "spec_blob": "dec788e64dc9d439a981fe08597daa3a71cddb6f",
        "compliance": "NOT_VERIFIED",
        "scope": "catalog_only",
        "note": "Requested defaults and discovery routes are not compiler or test evidence."
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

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
