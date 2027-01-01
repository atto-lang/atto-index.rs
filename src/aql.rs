//! AQL v0: bounded, typed tool-call syntax. No raw SQL or nested calls.
//! Grammar: call NAME, then zero or more KEY = JSON_SCALAR lines.
use serde_json::{Map, Value};

pub const MAX_QUERY: usize = 8192;
pub const MAX_ARGS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Coverage,
    Index,
}
#[derive(Debug, PartialEq)]
pub struct Query {
    pub name: String,
    pub args: Value,
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Digest,
    Limit,
    SliceLimit,
    SeedLimit,
    ByteLimit,
    Depth,
    Ordinal,
    Cursor,
    EscapeBoundary,
}
type Field = (&'static str, Kind, bool);
use Kind::*;
fn fields(service: Service, name: &str) -> Option<&'static [Field]> {
    Some(match (service, name) {
        (Service::Coverage, "list_coverage_maps") => {
            &[("after", Cursor, false), ("limit", Limit, false)]
        }
        (Service::Coverage, "coverage_summary") => &[("map_id", Digest, true)],

        (Service::Coverage, "find_uncovered_sites") => &[
            ("map_id", Digest, true),
            ("after", Ordinal, false),
            ("limit", Limit, false),
        ],
        (Service::Coverage, "find_tests_covering") => &[
            ("map_id", Digest, true),
            ("semantic_id", Text, true),
            ("after", Cursor, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_resolve") => {
            &[("target", Text, true), ("limit", Limit, false)]
        }
        (Service::Index, "atto_index_references") => {
            &[("target", Text, true), ("limit", Limit, false)]
        }
        (Service::Index, "atto_index_callers" | "atto_index_callees") => &[
            ("target", Text, true),
            ("depth", Depth, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_paths") => &[
            ("to", Text, true),
            ("from", Text, false),
            ("max_paths", Limit, false),
            ("max_depth", Depth, false),
        ],
        (Service::Index, "atto_index_related") => &[
            ("target", Text, true),
            ("direction", Text, false),
            ("max_depth", Depth, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_slice" | "atto_index_observed_slice") => &[
            ("at", Text, true),
            ("direction", Text, false),
            ("max_depth", Depth, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_questions") => &[("audience", Text, false)],
        (Service::Index, "atto_index_answer") => &[
            ("question", Text, true),
            ("target", Text, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_match_log") => {
            &[("message", Text, true), ("limit", Limit, false)]
        }
        (Service::Index, "atto_index_runs") => &[("run", Text, false), ("limit", Limit, false)],
        (Service::Index, "atto_index_races") => &[("target", Text, false), ("limit", Limit, false)],
        (Service::Index, "atto_index_run_diff") => &[
            ("before", Text, false),
            ("after", Text, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_run_function") => {
            &[("target", Text, true), ("run", Text, false)]
        }
        (Service::Index, "atto_index_effects") => {
            &[("target", Text, true), ("depth", Depth, false)]
        }
        (Service::Index, "atto_index_explain_non_execution") => &[("at", Text, true)],
        (Service::Index, "atto_index_escape_explain") => &[
            ("owner", Text, true),
            ("allocation_id", Digest, true),
            ("boundary", EscapeBoundary, true),
        ],
        (Service::Index, "atto_index_coverage_maps") => {
            &[("after", Cursor, false), ("limit", Limit, false)]
        }
        (Service::Index, "atto_index_coverage_gaps" | "atto_index_coverage_links") => &[
            ("map_id", Digest, true),
            ("after", Ordinal, false),
            ("limit", Limit, false),
        ],

        (Service::Index, "atto_index_fault_localization") => &[
            ("map_id", Digest, true),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_site_test_evidence") => &[
            ("map_id", Digest, true),
            ("semantic_id", Text, true),
            ("after", Cursor, false),
            ("limit", Limit, false),
        ],
        (Service::Index, "atto_index_investigate_failure_auto") => &[
            ("map_id", Digest, true),
            ("run_id", Text, true),
            ("max_seeds", SeedLimit, false),
            ("depth", Depth, false),
            ("limit", SliceLimit, false),
            ("max_bytes", ByteLimit, false),
        ],
        (Service::Index, "atto_index_differential_slice") => &[
            ("map_id", Digest, true),
            ("left_run", Text, true),
            ("right_run", Text, true),
            ("semantic_id", Text, true),
            ("depth", Depth, false),
            ("limit", SliceLimit, false),
        ],
        (Service::Index, "atto_index_coverage_slice" | "atto_index_investigate_failure") => &[
            ("map_id", Digest, true),
            ("run_id", Text, true),
            ("semantic_id", Text, true),
            ("depth", Depth, false),
            ("limit", SliceLimit, false),
        ],
        (Service::Index, "atto_index_contract_evidence") => &[
            ("map_id", Digest, true),
            ("semantic_id", Text, true),
            ("test_id", Text, true),
            ("contract_id", Text, true),
        ],
        (Service::Index, "atto_index_compare_runs") => &[
            ("map_id", Digest, true),
            ("left_run", Text, true),
            ("right_run", Text, true),
            ("after", Ordinal, false),
            ("limit", Limit, false),
        ],
        _ => return None,
    })
}
fn valid(kind: Kind, v: &Value) -> bool {
    match kind {
        Text | Cursor => v.as_str().is_some_and(|s| {
            s.len() <= 512
                && !s.chars().any(char::is_control)
                && (matches!(kind, Cursor) || !s.is_empty())
        }),
        Digest => v.as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }),
        EscapeBoundary => v.as_str().is_some_and(|s| {
            matches!(
                s,
                "return" | "longer_lived_store" | "suspension" | "actor_task" | "foreign"
                    | "unknown" | "deferred"
            )
        }),
        Limit => v.as_u64().is_some_and(|n| (1..=100).contains(&n)),
        SeedLimit => v.as_u64().is_some_and(|n| (1..=5).contains(&n)),
        ByteLimit => v.as_u64().is_some_and(|n| (4096..=262144).contains(&n)),
        SliceLimit => v.as_u64().is_some_and(|n| (1..=50).contains(&n)),
        Depth => v.as_u64().is_some_and(|n| (1..=8).contains(&n)),
        Ordinal => v.as_i64().is_some_and(|n| (-1..=1_000_000).contains(&n)),
    }
}
pub fn parse(service: Service, input: &str) -> Result<Query, String> {
    if input.len() > MAX_QUERY {
        return Err("AQL query too long".into());
    }
    let mut lines = input.lines();
    let first = lines.next().ok_or("missing AQL call")?;
    let name = first.strip_prefix("call ").ok_or("expected call NAME")?;
    let spec = fields(service, name).ok_or("unknown or disabled AQL tool")?;
    let mut args = Map::new();
    for line in lines {
        if args.len() >= MAX_ARGS {
            return Err("too many AQL arguments".into());
        }
        let (key, raw) = line.split_once(" = ").ok_or("expected KEY = JSON_SCALAR")?;
        let (_, kind, _) = spec
            .iter()
            .find(|f| f.0 == key)
            .ok_or("unknown AQL argument")?;
        if args.contains_key(key) {
            return Err("duplicate AQL argument".into());
        }
        // No nested objects/arrays. Limit JSON parser work with the input cap.
        let v: Value = serde_json::from_str(raw).map_err(|_| "invalid AQL value")?;
        if !valid(*kind, &v) {
            return Err("invalid AQL argument type or range".into());
        }
        args.insert(key.to_owned(), v);
    }
    for (key, _, required) in spec {
        if *required && !args.contains_key(*key) {
            return Err("missing required AQL argument".into());
        }
    }
    // Explicit limits keep AQL independent of native tool defaults.
    if spec.iter().any(|f| f.0 == "limit") && !args.contains_key("limit") {
        args.insert("limit".into(), Value::from(50));
    }
    if spec.iter().any(|f| f.0 == "depth") && !args.contains_key("depth") {
        args.insert("depth".into(), Value::from(3));
    }
    Ok(Query {
        name: name.into(),
        args: Value::Object(args),
    })
}
pub fn query_text(args: &Value) -> Result<&str, String> {
    let obj = args.as_object().ok_or("expected AQL argument object")?;
    if obj.len() != 1 {
        return Err("expected only query argument".into());
    }
    obj.get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing AQL query string".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_grammar_and_defaults() {
        let q = parse(Service::Coverage, "call list_coverage_maps").unwrap();
        assert_eq!(q.args["limit"], 50);
        let q = parse(Service::Index, "call atto_index_callers\ntarget = \"f\"").unwrap();
        assert_eq!(q.args["depth"], 3);
        assert_eq!(q.args["limit"], 50);
        let id = "a".repeat(64);
        assert!(parse(
            Service::Coverage,
            &format!("call coverage_summary\nmap_id = \"{id}\"")
        )
        .is_ok());
    }
    #[test]
    fn fail_closed_and_service_scoped() {
        for s in [
            "call execute_sql",
            "call execute_aql",
            "call atto_index_resolve\ntarget = \"f\"",
            "call list_coverage_maps\nlimit = 0",
            "call list_coverage_maps\nlimit = 101",
            "call list_coverage_maps\nlimit = 1.0",
            "call list_coverage_maps\nlimit = true",
            "call list_coverage_maps\nlimit = 1\nlimit = 2",
            "call list_coverage_maps\nunknown = 1",
            "call list_coverage_maps\nlimit = [1]",
            "call coverage_summary",
            "call coverage_summary\nmap_id = \"bad\"",
            "call list_coverage_maps\ncall coverage_summary",
        ] {
            assert!(parse(Service::Coverage, s).is_err(), "{s}");
        }
        assert!(parse(
            Service::Index,
            "call atto_index_callers\ntarget = \"f\"\ndepth = 9"
        )
        .is_err());
        assert!(parse(
            Service::Index,
            "call atto_index_resolve\ntarget = \"\\u0000\""
        )
        .is_err());
        assert!(parse(Service::Coverage, &"x".repeat(MAX_QUERY + 1)).is_err());
        assert!(
            query_text(&serde_json::json!({"query":"call list_coverage_maps","extra":1})).is_err()
        );
    }

    #[test]
    fn utf8_text_budget_matches_contract() {
        for (s, admitted) in [
            ("x".repeat(512), true),
            ("x".repeat(513), false),
            ("é".repeat(256), true),
            ("é".repeat(257), false),
            ("😀".repeat(128), true),
            ("😀".repeat(129), false),
        ] {
            let quoted = serde_json::to_string(&s).unwrap();
            let q = format!("call atto_index_resolve\ntarget = {quoted}");
            assert_eq!(
                parse(Service::Index, &q).is_ok(),
                admitted,
                "{} bytes",
                s.len()
            );
            let q = format!("call list_coverage_maps\nafter = {quoted}");
            assert_eq!(
                parse(Service::Coverage, &q).is_ok(),
                admitted,
                "{} bytes",
                s.len()
            );
        }
    }

    #[test]
    fn extended_index_queries_are_service_scoped_and_require_target() {
        for (name, key) in [
            ("atto_index_paths", "to"),
            ("atto_index_related", "target"),
            ("atto_index_slice", "at"),
            ("atto_index_observed_slice", "at"),
            ("atto_index_effects", "target"),
            ("atto_index_explain_non_execution", "at"),
        ] {
            let q = format!("call {name}\n{key} = \"main\"");
            assert!(parse(Service::Index, &q).is_ok(), "{name}");
            assert!(parse(Service::Coverage, &q).is_err(), "{name}");
            assert!(
                parse(Service::Index, &format!("call {name}")).is_err(),
                "{name}"
            );
            assert!(
                parse(Service::Index, &format!("{q}\nunknown = 1")).is_err(),
                "{name}"
            );
        }
        assert!(parse(
            Service::Index,
            "call atto_index_paths\nto = \"main\"\nmax_depth = 9"
        )
        .is_err());
        assert!(parse(
            Service::Index,
            "call atto_index_paths\nto = \"main\"\nmax_paths = 101"
        )
        .is_err());
    }

    #[test]
    fn raw_numeric_spellings_and_explicit_defaults() {
        for (raw, accepted) in [
            ("1", true),
            ("100", true),
            ("101", false),
            ("0", false),
            ("1.0", false),
            ("1e0", false),
            ("1E+0", false),
            ("100.0", false),
            ("01", false),
            ("+1", false),
            ("18446744073709551616", false),
            ("true", false),
            ("\"1\"", false),
        ] {
            let input = format!("call list_coverage_maps\nlimit = {raw}");
            assert_eq!(parse(Service::Coverage, &input).is_ok(), accepted, "{raw}");
        }
        for (raw, accepted) in [
            ("-1", true),
            ("0", true),
            ("1000000", true),
            ("-2", false),
            ("1000001", false),
            ("-1.0", false),
            ("0e0", false),
            ("1000000.0", false),
            ("null", false),
        ] {
            let input = format!(
                "call find_uncovered_sites\nmap_id = \"{}\"\nafter = {raw}",
                "a".repeat(64)
            );
            assert_eq!(parse(Service::Coverage, &input).is_ok(), accepted, "{raw}");
        }
        let q = parse(
            Service::Index,
            "call atto_index_callers\ntarget = \"f\"\nlimit = 1\ndepth = 8",
        )
        .unwrap();
        assert_eq!(q.args["limit"], 1);
        assert_eq!(q.args["depth"], 8);
        let q = parse(Service::Index, "call atto_index_paths\nto = \"f\"").unwrap();
        assert!(q.args.get("max_paths").is_none());
        assert!(q.args.get("max_depth").is_none());
    }

    #[test]
    fn finite_budget_boundary() {
        for n in 0..=150 {
            let ok = parse(
                Service::Coverage,
                &format!("call list_coverage_maps\nlimit = {n}"),
            )
            .is_ok();
            assert_eq!(ok, (1..=100).contains(&n));
        }
        for n in 0..=30 {
            let ok = parse(
                Service::Index,
                &format!("call atto_index_callers\ntarget = \"f\"\ndepth = {n}"),
            )
            .is_ok();
            assert_eq!(ok, (1..=8).contains(&n));
        }
    }
}
