use crate::{
    local_aql::{parse, validate},
    store::Store,
};
use serde_json::{json, Value};
/// (name, type) pairs of a tool's parameters.
type Params = &'static [(&'static str, &'static str)];
pub fn schema() -> Value {
    json!({"version":"aql-preview-1","examples":[{"label":"Static manifest","query":"FROM index.manifest"},{"label":"Resolve symbol","query":"FROM index.symbol WHERE target eq \"main\" LIMIT 30"},{"label":"Callers","query":"FROM index.callers WHERE target eq \"main\" AND depth eq 3 LIMIT 30"},{"label":"Callees","query":"FROM index.callees WHERE target eq \"main\" LIMIT 30"},{"label":"References","query":"FROM index.references WHERE target eq \"main\" LIMIT 30"},{"label":"Runtime maps","query":"FROM coverage.maps LIMIT 30"},{"label":"Coverage identity links (replace MAP_ID)","query":"FROM coverage.links WHERE map_id eq \"MAP_ID\" LIMIT 30"},{"label":"Runtime gaps (replace MAP_ID)","query":"FROM coverage.gaps WHERE map_id eq \"MAP_ID\" LIMIT 30"}]})
}
pub fn query(store: &Store, input: &str) -> Result<Value, String> {
    let mut p = parse(input)?;
    let (name, required, optional): (&str, Params, Params) = match p.dataset.as_str() {
        "index.manifest" => ("atto_index_coverage_manifest", &[], &[]),
        "index.symbol" => (
            "atto_index_resolve",
            &[("target", "string")],
            &[("limit", "limit")],
        ),
        "index.references" => (
            "atto_index_references",
            &[("target", "string")],
            &[("limit", "limit")],
        ),
        "index.callers" => (
            "atto_index_callers",
            &[("target", "string")],
            &[("depth", "depth"), ("limit", "limit")],
        ),
        "index.callees" => (
            "atto_index_callees",
            &[("target", "string")],
            &[("depth", "depth"), ("limit", "limit")],
        ),
        "coverage.maps" => (
            "atto_index_coverage_maps",
            &[],
            &[("after", "cursor"), ("limit", "limit")],
        ),
        "coverage.links" => (
            "atto_index_coverage_links",
            &[("map_id", "digest")],
            &[("after", "integer"), ("limit", "limit")],
        ),
        "coverage.gaps" => (
            "atto_index_coverage_gaps",
            &[("map_id", "digest")],
            &[("after", "integer"), ("limit", "limit")],
        ),
        _ => return Err("unknown index dataset".into()),
    };
    validate(&p, required, optional)?;
    if optional.iter().any(|(k, _)| *k == "limit") {
        p.args.entry("limit").or_insert(json!(30));
    }
    store.with_query_budget(|| crate::mcp::call_tool(store, None, name, &Value::Object(p.args)))
}
