//! Read-only bounded JSON facade shared by CLI and MCP; all results are partial.
use crate::{
    error_call_sidecar::{Boundary, CallLink, HandlerCandidate, PathEnd},
    error_inventory_store,
    error_site_sidecar::{Kind, Profile, SiteKey},
    store::Store,
    Result,
};
use serde_json::{json, Value};

const MAX_RESPONSE: usize = 256 * 1024;
pub const TOOL: &str = "atto_index_error_flow";

const OPS: [&str; 23] = [
    "snapshot",
    "sites",
    "origins",
    "call_origins",
    "selected_call",
    "callers",
    "origin_calls",
    "destinations",
    "sources",
    "catch_origins",
    "handlers",
    "witness",
    "catch_witness",
    "coverage_gaps",
    "path_snapshot",
    "path_summary",
    "path_witnesses",
    "path_channel_witnesses",
    "path_event_witnesses",
    "sparse_obligation_snapshot",
    "sparse_obligation_witnesses",
    "obligation_snapshot",
    "obligation_findings",
];
const BASE_FIELDS: [&str; 3] = ["op", "unit", "profile"];

fn fields_for(op: &str) -> Result<&'static [&'static str]> {
    match op {
        "snapshot" => Ok(&[]),
        "sites" | "coverage_gaps" => Ok(&["generation", "graph_sha256", "offset", "limit"]),
        "origins" | "call_origins" | "selected_call" | "callers" | "origin_calls"
        | "destinations" | "sources" | "catch_origins" => {
            Ok(&["generation", "graph_sha256", "site", "offset", "limit"])
        }
        "handlers" => Ok(&["generation", "graph_sha256", "site", "depth", "paths"]),
        "witness" | "catch_witness" => Ok(&["generation", "graph_sha256", "site", "origin"]),
        "obligation_snapshot" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "wire_sha256",
        ]),
        "obligation_findings" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "wire_sha256",
            "obligation_sha256",
            "max_nodes",
            "offset",
            "limit",
        ]),
        "sparse_obligation_snapshot" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "path_sha256",
        ]),
        "sparse_obligation_witnesses" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "path_sha256",
            "wire_sha256",
            "max_nodes",
        ]),
        "path_snapshot" => Ok(&["generation", "graph_sha256", "site", "boundary"]),
        "path_summary" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "wire_sha256",
        ]),
        "path_event_witnesses" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "wire_sha256",
            "event_node",
            "max_nodes",
        ]),
        "path_witnesses" | "path_channel_witnesses" => Ok(&[
            "generation",
            "graph_sha256",
            "site",
            "boundary",
            "wire_sha256",
            "max_nodes",
        ]),
        _ => Err("unknown error flow operation".into()),
    }
}
fn required_for(op: &str) -> Vec<&'static str> {
    let mut keys = BASE_FIELDS.to_vec();
    if op != "snapshot" {
        keys.extend(["generation", "graph_sha256"]);
    }
    if !matches!(op, "snapshot" | "sites" | "coverage_gaps") {
        keys.push("site");
    }
    if matches!(op, "witness" | "catch_witness") {
        keys.push("origin");
    }
    if matches!(
        op,
        "path_snapshot"
            | "path_summary"
            | "path_witnesses"
            | "path_channel_witnesses"
            | "path_event_witnesses"
    ) {
        keys.push("boundary");
    }
    if matches!(
        op,
        "path_summary" | "path_witnesses" | "path_channel_witnesses" | "path_event_witnesses"
    ) {
        keys.push("wire_sha256");
    }
    if matches!(
        op,
        "sparse_obligation_snapshot" | "sparse_obligation_witnesses"
    ) {
        keys.extend(["boundary", "path_sha256"]);
    }
    if op == "sparse_obligation_witnesses" {
        keys.push("wire_sha256");
    }
    if matches!(op, "obligation_snapshot" | "obligation_findings") {
        keys.extend(["boundary", "wire_sha256"]);
    }
    if op == "obligation_findings" {
        keys.push("obligation_sha256");
    }
    if op == "path_event_witnesses" {
        keys.push("event_node");
    }
    keys
}
fn schema_branches() -> Vec<Value> {
    OPS.iter()
        .map(|op| {
            let mut properties = serde_json::Map::new();
            for field in BASE_FIELDS
                .iter()
                .chain(fields_for(op).expect("registered operation").iter())
            {
                properties.insert((*field).to_owned(), json!({}));
            }
            properties.insert("op".into(), json!({"const":op}));
            json!({"type":"object","properties":properties,"additionalProperties":false,
            "required":required_for(op)})
        })
        .collect()
}

pub fn tool() -> Value {
    json!({"name":TOOL,"description":"Query a persisted partial error inventory. Start with snapshot, then pass its generation and graph_sha256 to every other operation. Use sites to discover opaque site keys. origins/callers require a declaration root; call_origins/selected_call require a call site; origin_calls/handlers require explicit failure origins; destinations/sources query lexical candidates (sources requires catch); catch_origins returns conditional ordinary-throw candidates through direct local calls and requires a catch; witness requires call site and origin; catch_witness requires catch site and ordinary throw origin and returns a conditional direct-only chain; coverage_gaps lists unresolved semantic evidence. Path_snapshot discovers a declaration/boundary path digest under the parent graph pin; path_summary, path_witnesses and path_channel_witnesses require that digest. Channel witnesses preserve distinct sets of THROW, RAISE and ERR, not event order or discharge. Path_event_witnesses selects a wire-local event_node discovered in path_snapshot; requires the same wire digest. Sparse_obligation_snapshot discovers the sparse child under path_sha256; sparse_obligation_witnesses requires the child wire_sha256. Obligation_snapshot discovers the dense child under wire_sha256; obligation_findings requires obligation_sha256. Distinct schemas, never interchangeable. Witnesses are shortest structural candidates, not exhaustive paths or feasible traces. Candidates are not actual execution, coverage or recovery proofs.",
      "inputSchema":{"type":"object","additionalProperties":false,
        "properties":{
          "op":{"type":"string","enum":OPS},
          "unit":{"type":"string","maxLength":512},"profile":{"type":"string","enum":["STRICT","COMPATIBILITY"]},
          "generation":{"type":"integer","minimum":0},"graph_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},
          "site":site_schema(),"origin":site_schema(),
          "boundary":{"type":"string","enum":["CALLABLE","CLOSED"]},
          "path_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},
          "obligation_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},
          "wire_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},
          "event_node":{"type":"integer","minimum":0,"maximum":4095},
          "max_nodes":{"type":"integer","minimum":1,"maximum":128},
          "offset":{"type":"integer","minimum":0,"maximum":4096},
          "limit":{"type":"integer","minimum":1,"maximum":100},
          "depth":{"type":"integer","minimum":1,"maximum":8},
          "paths":{"type":"integer","minimum":1,"maximum":4}},
        "required":["op","unit","profile"],
        "oneOf":schema_branches()}})
}
fn site_schema() -> Value {
    json!({"type":"object","additionalProperties":false,
        "required":["snapshot","module","declaration","node"],
        "properties":{"snapshot":{"type":"string","pattern":"^[0-9a-f]{64}$"},
        "module":{"type":"integer","minimum":0,"maximum":4095},
        "declaration":{"type":"integer","minimum":0,"maximum":4095},
        "node":{"type":"integer","minimum":0,"maximum":4095}}})
}
pub fn profile(s: &str) -> Result<Profile> {
    match s {
        "STRICT" => Ok(Profile::Strict),
        "COMPATIBILITY" => Ok(Profile::Compatibility),
        _ => Err("invalid error inventory profile".into()),
    }
}
pub fn digest(s: &str) -> Result<&str> {
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid snapshot digest".into());
    }
    Ok(s)
}
fn text<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing or invalid {k}"))
}
fn int(a: &Value, k: &str, min: u64, max: u64, default: Option<u64>) -> Result<u64> {
    match a.get(k) {
        Some(v) => v.as_u64().filter(|n| (min..=max).contains(n)),
        None => default,
    }
    .ok_or_else(|| format!("missing or invalid {k}"))
}
fn key(a: &Value, k: &str) -> Result<SiteKey> {
    let v = a.get(k).ok_or_else(|| format!("missing {k}"))?;
    let o = v.as_object().ok_or("site key must be object")?;
    if o.len() != 4
        || o.keys()
            .any(|k| !["snapshot", "module", "declaration", "node"].contains(&k.as_str()))
    {
        return Err("invalid site key fields".into());
    }
    Ok(SiteKey {
        snapshot: digest(text(v, "snapshot")?)?.to_owned(),
        module: int(v, "module", 0, 4095, None)? as usize,
        declaration: int(v, "declaration", 0, 4095, None)? as usize,
        node: int(v, "node", 0, 4095, None)? as usize,
    })
}
fn key_json(k: &SiteKey) -> Value {
    json!({"snapshot":k.snapshot,"module":k.module,"declaration":k.declaration,"node":k.node})
}
fn link_json(l: &CallLink) -> Value {
    json!({"caller":key_json(&l.caller),"target":key_json(&l.target),
        "boundary":match l.boundary{Boundary::Direct=>"DIRECT",Boundary::Trap=>"TRAP"}})
}
fn end_label(e: PathEnd) -> &'static str {
    match e {
        PathEnd::NoKnownCaller => "NO_KNOWN_CALLER",
        PathEnd::TrapBoundary => "TRAP_CANDIDATE",
        PathEnd::RecursiveContext => "RECURSIVE_CONTEXT",
        PathEnd::DepthLimit => "DEPTH_LIMIT",
        PathEnd::NonOrdinary => "NON_ORDINARY",
    }
}
fn page<T>(
    items: Vec<T>,
    offset: usize,
    limit: usize,
    encode: impl Fn(&T) -> Value,
) -> Result<Value> {
    let total = items.len();
    if offset > total {
        return Err("offset outside candidate list".into());
    }
    let values: Vec<Value> = items.iter().skip(offset).take(limit).map(encode).collect();
    let next = offset + values.len();
    Ok(json!({"items":values,"candidate_count":total,
        "next_offset":if next<total{Some(next)}else{None}}))
}
pub(crate) fn admit_args(a: &Value) -> Result<()> {
    let obj = a.as_object().ok_or("error flow arguments must be object")?;
    let op = text(a, "op")?;
    let extras = fields_for(op)?;
    if obj
        .keys()
        .any(|k| !BASE_FIELDS.contains(&k.as_str()) && !extras.contains(&k.as_str()))
    {
        return Err("unexpected error flow argument".into());
    }
    if required_for(op).iter().any(|k| !obj.contains_key(*k)) {
        return Err("missing required error flow argument".into());
    }
    let unit = text(a, "unit")?;
    if unit.len() > 512 {
        return Err("unit path budget".into());
    }
    crate::facts::validate_unit_path(unit)?;
    profile(text(a, "profile")?)?;
    for field in [
        "graph_sha256",
        "path_sha256",
        "wire_sha256",
        "obligation_sha256",
    ] {
        if obj.contains_key(field) {
            digest(text(a, field)?)?;
        }
    }
    for field in ["site", "origin"] {
        if obj.contains_key(field) {
            key(a, field)?;
        }
    }
    if obj.contains_key("boundary") {
        path_boundary(a)?;
    }
    for (field, min, max) in [
        ("generation", 0, i64::MAX as u64),
        ("event_node", 0, 4095),
        ("max_nodes", 1, 128),
        ("offset", 0, 4096),
        ("limit", 1, 100),
        ("depth", 1, 8),
        ("paths", 1, 4),
    ] {
        if obj.contains_key(field) {
            int(a, field, min, max, None)?;
        }
    }
    Ok(())
}

/// This function owns its own database read transaction via current().
/// Callers must not wrap it in Store::read_snapshot a second time.
pub fn query(store: &Store, a: &Value) -> Result<Value> {
    let obj = a.as_object().ok_or("error flow arguments must be object")?;
    let op = text(a, "op")?;
    let extras = fields_for(op)?;
    if obj
        .keys()
        .any(|k| !BASE_FIELDS.contains(&k.as_str()) && !extras.contains(&k.as_str()))
    {
        return Err("unexpected error flow argument".into());
    }
    if required_for(op).iter().any(|k| !obj.contains_key(*k)) {
        return Err("missing required error flow argument".into());
    }
    let unit = text(a, "unit")?;
    if unit.len() > 512 {
        return Err("unit path budget".into());
    }
    crate::facts::validate_unit_path(unit)?;
    let p = profile(text(a, "profile")?)?;
    let generation = if op == "snapshot" {
        store.generation()?
    } else {
        int(a, "generation", 0, i64::MAX as u64, None)? as i64
    };
    let expected = if op == "snapshot" {
        None
    } else {
        Some(digest(text(a, "graph_sha256")?)?)
    };
    if matches!(
        op,
        "sparse_obligation_snapshot" | "sparse_obligation_witnesses"
    ) {
        return sparse_obligation_query(
            store,
            a,
            op,
            unit,
            p,
            generation,
            expected.ok_or("missing parent graph digest")?,
        );
    }
    if matches!(op, "obligation_snapshot" | "obligation_findings") {
        return obligation_query(
            store,
            a,
            op,
            unit,
            p,
            generation,
            expected.ok_or("missing parent graph digest")?,
        );
    }
    if matches!(
        op,
        "path_snapshot"
            | "path_summary"
            | "path_witnesses"
            | "path_channel_witnesses"
            | "path_event_witnesses"
    ) {
        return path_query(
            store,
            a,
            op,
            unit,
            p,
            generation,
            expected.ok_or("missing parent graph digest")?,
        );
    }
    let Some(stored) = error_inventory_store::current(store, unit, p, generation)? else {
        if op != "snapshot" {
            return Err("error inventory absent; publish and discover snapshot".into());
        }
        return Ok(
            json!({"status":"MISSING","unit":unit,"generation":generation,
            "profile":text(a,"profile")?,"complete":false,"proof_available":false,"unknown_remainder":true}),
        );
    };
    let g = &stored.graph;
    let h = g.graph_sha256();
    if expected.is_some_and(|e| e != h) {
        return Err("stale error graph; discover snapshot again".into());
    }
    let offset = int(a, "offset", 0, 4096, Some(0))? as usize;
    let limit = int(a, "limit", 1, 100, Some(30))? as usize;
    let data = match op {
        "snapshot" => json!({"site_count":g.lexical().sites().len()}),
        "sites" => page(g.lexical().sites(), offset, limit, |s| {
            json!({
            "key":key_json(&s.key),"kind":format!("{:?}",s.kind),"function_name":s.function_name,"arity":s.arity})
        })?,
        "coverage_gaps" => {
            // Lexical sidecars are partial even when every listed call has
            // a selected declaration. The absence of a row is not coverage.
            let gaps: Vec<_> = g
                .lexical()
                .sites()
                .into_iter()
                .filter_map(|s| {
                    let reason = match s.kind {
                        Kind::Throw | Kind::Raise | Kind::Panic => "NOMINAL_ORIGIN_UNVERIFIED",
                        Kind::Catch => "NOMINAL_HANDLER_AND_ACTIVATION_UNVERIFIED",
                        Kind::CallGap => "CALL_CONTEXT_OR_OPERAND_UNVERIFIED",
                        Kind::TrapGap => "TRAP_CONVERSION_AND_OBLIGATION_UNVERIFIED",
                        Kind::RecoverGap => "RECOVERY_BOUNDARY_UNVERIFIED",
                        Kind::AwaitGap => "AWAIT_JOIN_OUTCOME_UNVERIFIED",
                        Kind::TaskGap => "TASK_DOMAIN_AND_OUTCOME_UNVERIFIED",
                        Kind::DeferGap | Kind::Finally => "CLEANUP_ROUTE_UNVERIFIED",
                        Kind::Gap => "UNSUPPORTED_SITE",
                        _ => return None,
                    };
                    Some((s.key, reason))
                })
                .collect();
            page(
                gaps,
                offset,
                limit,
                |(k, reason)| json!({"site":key_json(k),"reason":reason}),
            )?
        }
        "origins" => page(
            g.may_origins(&key(a, "site")?, h)?.origins,
            offset,
            limit,
            key_json,
        )?,
        "call_origins" => page(
            g.may_origins_at_call(&key(a, "site")?, h)?.origins,
            offset,
            limit,
            key_json,
        )?,
        "selected_call" => page(
            g.selected_call(&key(a, "site")?, h)?.links,
            offset,
            limit,
            link_json,
        )?,
        "callers" => page(
            g.callers(&key(a, "site")?, h)?.links,
            offset,
            limit,
            link_json,
        )?,
        "origin_calls" => page(
            g.may_calls_for_origin(&key(a, "site")?, h)?.links,
            offset,
            limit,
            link_json,
        )?,
        "destinations" => page(
            g.lexical()
                .lexical_destinations(&key(a, "site")?)?
                .candidates,
            offset,
            limit,
            key_json,
        )?,
        "sources" => page(
            g.lexical().lexical_sources(&key(a, "site")?)?.candidates,
            offset,
            limit,
            key_json,
        )?,
        "catch_origins" => {
            let mut data = page(
                g.may_origins_for_catch(&key(a, "site")?, h)?.origins,
                offset,
                limit,
                key_json,
            )?;
            data["nominal_match"] = json!("UNKNOWN");
            data["conditional_on_prior_catches_declining"] = json!(true);
            data
        }
        "handlers" => {
            let r = g.candidate_handler_paths(
                &key(a, "site")?,
                h,
                int(a, "depth", 1, 8, Some(4))? as usize,
                int(a, "paths", 1, 4, Some(2))? as usize,
            )?;
            let paths:Vec<_>=r.paths.iter().map(|p|json!({
                "calls":p.calls.iter().map(link_json).collect::<Vec<_>>(),
                "handlers":p.handlers.iter().map(|h|match h{
                    HandlerCandidate::Catch(k)=>json!({"kind":"CATCH","site":key_json(k),"nominal_match":"UNKNOWN"}),
                    HandlerCandidate::Trap(k)=>json!({"kind":"TRAP","site":key_json(k),"nominal_match":"NOT_APPLICABLE"})
                }).collect::<Vec<_>>(),"end":end_label(p.end)
            })).collect();
            json!({"paths":paths,"truncated":r.truncated,"conditional_on_prior_catches_declining":true})
        }
        "catch_witness" => {
            let w = g.witness_for_catch(&key(a, "site")?, &key(a, "origin")?, h)?;
            json!({"origin":key_json(&w.origin),"links":w.links.as_ref().map(|l|l.iter().map(link_json).collect::<Vec<_>>()),
                "witness_budget_exceeded":w.witness_budget_exceeded,
                "nominal_match":"UNKNOWN","conditional_on_prior_catches_declining":true})
        }
        "witness" => {
            let w = g.witness_at_call(&key(a, "site")?, &key(a, "origin")?, h)?;
            json!({"origin":key_json(&w.origin),"links":w.links.as_ref().map(|l|l.iter().map(link_json).collect::<Vec<_>>()),
                "witness_budget_exceeded":w.witness_budget_exceeded})
        }
        _ => return Err("unknown error flow operation".into()),
    };
    let result = json!({"status":"PARTIAL","unit":unit,"profile":text(a,"profile")?,
        "generation":generation,"graph_sha256":h,"site_snapshot":g.lexical().snapshot(),
        "complete":false,"proof_available":false,"unknown_remainder":true,"data":data});
    if result.to_string().len() > MAX_RESPONSE {
        return Err("error flow response exceeds budget; reduce limit/depth/paths".into());
    }
    Ok(result)
}

fn path_boundary(a: &Value) -> Result<crate::error_flow_reference::BoundaryKind> {
    use crate::error_flow_reference::BoundaryKind;
    match text(a, "boundary")? {
        "CALLABLE" => Ok(BoundaryKind::Callable),
        "CLOSED" => Ok(BoundaryKind::Closed),
        _ => Err("invalid path boundary".into()),
    }
}
fn path_query(
    store: &Store,
    a: &Value,
    op: &str,
    unit: &str,
    p: Profile,
    generation: i64,
    graph: &str,
) -> Result<Value> {
    let root = key(a, "site")?;
    let b = path_boundary(a)?;
    let found = if op == "path_snapshot" {
        error_inventory_store::discover_path(
            store,
            error_inventory_store::PathScope {
                unit,
                profile: p,
                generation,
                expected_graph: graph,
                root: &root,
                boundary: b,
            },
        )?
    } else {
        error_inventory_store::current_path(
            store,
            error_inventory_store::PathScope {
                unit,
                profile: p,
                generation,
                expected_graph: graph,
                root: &root,
                boundary: b,
            },
            digest(text(a, "wire_sha256")?)?,
        )?
    };
    let Some(inv) = found else {
        if op != "path_snapshot" {
            return Err("path inventory absent; discover again".into());
        }
        return Ok(
            json!({"status":"MISSING","unit":unit,"profile":text(a,"profile")?,
            "generation":generation,"graph_sha256":graph,"site":key_json(&root),"boundary":text(a,"boundary")?,
            "complete":false,"proof_available":false,"unknown_remainder":true}),
        );
    };
    let data = match op {
        "path_snapshot" => json!({"node_count":inv.events().len(),
            "event_nodes":inv.events().iter().enumerate().filter_map(|(node,e)|{
                use crate::error_flow_reference::RecoverableEvent;
                e.map(|e|json!({"node":node,"channel":match e{
                    RecoverableEvent::Throw=>"THROW",RecoverableEvent::Raise=>"RAISE",RecoverableEvent::Err=>"ERR"}}))
            }).collect::<Vec<_>>() }),
        "path_summary" => {
            let c = inv.candidates()?;
            json!({"happy_return":c.happy_return,"return_after_failure":c.return_after_failure,
                "error_response":c.error_response,"propagated":c.propagated,"panic":c.panic,
                "cancelled":c.cancelled,"forbidden_escape":c.forbidden_escape,
                "possible_cycle":c.possible_cycle,"unknown_remainder":c.unknown_remainder,
                "classification":"STRUCTURAL_CANDIDATES_ONLY"})
        }
        "path_event_witnesses" => {
            let event = int(a, "event_node", 0, 4095, None)? as usize;
            let limit = int(a, "max_nodes", 1, 128, Some(64))? as usize;
            let items: Vec<_> = inv
                .event_witnesses(event, limit)?
                .iter()
                .map(|w| {
                    json!({"outcome":w.outcome,"terminal_node":w.terminal_node,
                    "node_count":w.node_count,"nodes":w.nodes,
                    "witness_omitted_for_budget":w.nodes.is_none()})
                })
                .collect();
            json!({"event_node":event,"items":items,
                "selection":"ONE_SHORTEST_STRUCTURAL_WITNESS_PER_OUTCOME_CONTAINING_SELECTED_EVENT",
                "identity":"WIRE_LOCAL_EVENT_NODE","exhaustive_paths":false,
                "feasibility":"UNKNOWN","discharge":"UNKNOWN"})
        }
        "path_channel_witnesses" => {
            let limit = int(a, "max_nodes", 1, 128, Some(64))? as usize;
            let items: Vec<_> = inv
                .channel_witnesses(limit)?
                .iter()
                .map(|w| {
                    let channels: Vec<_> = [(1, "THROW"), (2, "RAISE"), (4, "ERR")]
                        .into_iter()
                        .filter_map(|(bit, label)| {
                            if w.channels & bit != 0 {
                                Some(label)
                            } else {
                                None
                            }
                        })
                        .collect();
                    json!({"outcome":w.outcome,"channels":channels,"terminal_node":w.terminal_node,
                    "node_count":w.node_count,"nodes":w.nodes,
                    "witness_omitted_for_budget":w.nodes.is_none()})
                })
                .collect();
            json!({"items":items,"selection":"ONE_SHORTEST_STRUCTURAL_WITNESS_PER_OUTCOME_AND_CHANNEL_SET",
                "exhaustive_paths":false,"feasibility":"UNKNOWN","discharge":"UNKNOWN"})
        }
        "path_witnesses" => {
            let limit = int(a, "max_nodes", 1, 128, Some(64))? as usize;
            let items:Vec<_>=inv.witnesses(limit)?.iter().map(|w|{
                let events=w.nodes.as_ref().map(|ids|ids.iter().filter_map(|&id|{
                    use crate::error_flow_reference::RecoverableEvent;
                    inv.events()[id].map(|e|json!({"node":id,"channel":match e{
                        RecoverableEvent::Throw=>"THROW",RecoverableEvent::Raise=>"RAISE",RecoverableEvent::Err=>"ERR"
                    }}))
                }).collect::<Vec<_>>());
                json!({"outcome":w.outcome,"terminal_node":w.terminal_node,"failure_seen":w.failure_seen,
                    "node_count":w.node_count,"nodes":w.nodes,"recoverable_events":events,
                    "witness_omitted_for_budget":w.nodes.is_none()})
            }).collect();
            json!({"items":items,"selection":"ONE_SHORTEST_STRUCTURAL_WITNESS_PER_OUTCOME_AND_HISTORY",
                "exhaustive_paths":false,"feasibility":"UNKNOWN"})
        }
        _ => return Err("invalid path query".into()),
    };
    let r = json!({"status":"PARTIAL","unit":unit,"profile":text(a,"profile")?,"generation":generation,
        "graph_sha256":graph,"wire_sha256":inv.wire_sha256(),"site":key_json(&root),"boundary":text(a,"boundary")?,
        "complete":false,"proof_available":false,"unknown_remainder":true,"data":data});
    if r.to_string().len() > MAX_RESPONSE {
        return Err("path response budget".into());
    }
    Ok(r)
}

/// Operator-local only: not registered as an MCP tool or query operation.
/// File reading and writable Store creation remain the CLI's responsibility.
pub fn publish_path_local(store: &mut Store, a: &Value, wire: &[u8]) -> Result<Value> {
    let fields = [
        "unit",
        "profile",
        "generation",
        "graph_sha256",
        "site",
        "boundary",
        "prior_wire_sha256",
    ];
    let o = a
        .as_object()
        .ok_or("path publication request must be object")?;
    if o.len() != fields.len() || fields.iter().any(|k| !o.contains_key(*k)) {
        return Err("invalid path publication fields".into());
    }
    let unit = text(a, "unit")?;
    if unit.len() > 512 {
        return Err("unit path budget".into());
    }
    crate::facts::validate_unit_path(unit)?;
    let p = profile(text(a, "profile")?)?;
    let generation = int(a, "generation", 0, i64::MAX as u64, None)? as i64;
    let graph = digest(text(a, "graph_sha256")?)?;
    let root = key(a, "site")?;
    let b = path_boundary(a)?;
    let prior = if a["prior_wire_sha256"].is_null() {
        None
    } else {
        Some(digest(text(a, "prior_wire_sha256")?)?)
    };
    let r = error_inventory_store::publish_path(
        store,
        error_inventory_store::PathScope {
            unit,
            profile: p,
            generation,
            expected_graph: graph,
            root: &root,
            boundary: b,
        },
        prior,
        wire,
    )?;
    Ok(
        json!({"status":"PARTIAL","unit":unit,"profile":text(a,"profile")?,
        "generation":r.generation,"graph_sha256":graph,"wire_sha256":r.wire_sha256,"site":key_json(&root),
        "boundary":text(a,"boundary")?,"changed":r.changed,"complete":false,"proof_available":false,"unknown_remainder":true}),
    )
}

fn sparse_obligation_query(
    store: &Store,
    a: &Value,
    op: &str,
    unit: &str,
    p: Profile,
    generation: i64,
    graph: &str,
) -> Result<Value> {
    let root = key(a, "site")?;
    let b = path_boundary(a)?;
    let path = digest(text(a, "path_sha256")?)?;
    let expected = if op == "sparse_obligation_witnesses" {
        Some(digest(text(a, "wire_sha256")?)?)
    } else {
        None
    };
    let found = error_inventory_store::read_obligations(
        store,
        error_inventory_store::PathScope {
            unit,
            profile: p,
            generation,
            expected_graph: graph,
            root: &root,
            boundary: b,
        },
        path,
        expected,
    )?;
    let Some(inv) = found else {
        if expected.is_some() {
            return Err("obligation inventory absent; discover again".into());
        }
        return Ok(
            json!({"status":"MISSING","unit":unit,"profile":text(a,"profile")?,
            "generation":generation,"graph_sha256":graph,"path_sha256":path,"site":key_json(&root),
            "boundary":text(a,"boundary")?,"complete":false,"proof_available":false,"unknown_remainder":true}),
        );
    };
    let data = if op == "sparse_obligation_snapshot" {
        let slots:Vec<_>=inv.obligations().iter().enumerate().map(|(i,o)|{
            use crate::error_flow_reference::RecoverableEvent;
            json!({"slot":i,"event_node":inv.event_nodes()[i],"nominal_digest":o.nominal,
                "channel":match o.channel{RecoverableEvent::Throw=>"THROW",RecoverableEvent::Raise=>"RAISE",RecoverableEvent::Err=>"ERR"}})
        }).collect();
        json!({"slots":slots,"identity":"WIRE_LOCAL_ONE_SHOT_SLOT"})
    } else {
        let limit = int(a, "max_nodes", 1, 128, Some(64))? as usize;
        let report = inv.analyze(limit)?;
        let items:Vec<_>=report.witnesses.iter().map(|w|json!({
            "finding":obligation_finding_label(w.finding),"slot":w.slot,"node":w.node,
            "pending_slots":w.pending_slots,"claimed_slots":w.claimed_slots,
            "node_count":w.node_count,"nodes":w.nodes,"witness_omitted_for_budget":w.nodes.is_none()
        })).collect();
        json!({"items":items,"reachable_states":report.reachable_states,"possible_cycle":report.possible_cycle,
            "classification":"STRUCTURAL_CANDIDATES_ONLY","feasibility":"UNKNOWN","discharge":"UNPROVEN"})
    };
    let result = json!({"status":"PARTIAL","unit":unit,"profile":text(a,"profile")?,"generation":generation,
        "graph_sha256":graph,"path_sha256":path,"wire_sha256":inv.wire_sha256(),"site":key_json(&root),
        "boundary":text(a,"boundary")?,"complete":false,"proof_available":false,"unknown_remainder":true,"data":data});
    if result.to_string().len() > MAX_RESPONSE {
        return Err("obligation response budget".into());
    }
    Ok(result)
}

/// Operator-local only. No publication operation is registered in MCP.
pub fn publish_sparse_obligations_local(
    store: &mut Store,
    a: &Value,
    wire: &[u8],
) -> Result<Value> {
    let fields = [
        "unit",
        "profile",
        "generation",
        "graph_sha256",
        "site",
        "boundary",
        "path_sha256",
        "prior_wire_sha256",
    ];
    let o = a
        .as_object()
        .ok_or("obligation publication request must be object")?;
    if o.len() != fields.len() || fields.iter().any(|k| !o.contains_key(*k)) {
        return Err("invalid obligation publication fields".into());
    }
    let unit = text(a, "unit")?;
    if unit.len() > 512 {
        return Err("unit path budget".into());
    }
    crate::facts::validate_unit_path(unit)?;
    let p = profile(text(a, "profile")?)?;
    let generation = int(a, "generation", 0, i64::MAX as u64, None)? as i64;
    let graph = digest(text(a, "graph_sha256")?)?;
    let path = digest(text(a, "path_sha256")?)?;
    let root = key(a, "site")?;
    let b = path_boundary(a)?;
    let prior = if a["prior_wire_sha256"].is_null() {
        None
    } else {
        Some(digest(text(a, "prior_wire_sha256")?)?)
    };
    let r = error_inventory_store::publish_sparse_obligations(
        store,
        error_inventory_store::PathScope {
            unit,
            profile: p,
            generation,
            expected_graph: graph,
            root: &root,
            boundary: b,
        },
        path,
        prior,
        wire,
    )?;
    Ok(
        json!({"status":"PARTIAL","unit":unit,"profile":text(a,"profile")?,"generation":r.generation,
        "graph_sha256":graph,"path_sha256":path,"wire_sha256":r.wire_sha256,"site":key_json(&root),
        "boundary":text(a,"boundary")?,"changed":r.changed,"complete":false,"proof_available":false,"unknown_remainder":true}),
    )
}

// Stable wire labels are explicit; Debug formatting is not a version contract.
fn obligation_finding_label(f: crate::error_obligation_reference::Finding) -> &'static str {
    use crate::error_obligation_reference::Finding::*;
    match f {
        Reissued => "Reissued",
        ClaimNotPending => "ClaimNotPending",
        ClaimIdentityMismatch => "ClaimIdentityMismatch",
        DischargeNotClaimed => "DischargeNotClaimed",
        TrapNotPending => "TrapNotPending",
        TrapWrongChannel => "TrapWrongChannel",
        OutstandingAtReturn => "OutstandingAtReturn",
        OutstandingAtResponse => "OutstandingAtResponse",
        TransferNotLive => "TransferNotLive",
        ClosedTransfer => "ClosedTransfer",
        OtherOutstandingAtTransfer => "OtherOutstandingAtTransfer",
        PanicCleanupUnknown => "PanicCleanupUnknown",
        CancelCleanupUnknown => "CancelCleanupUnknown",
        Gap => "Gap",
        ReturnWithoutLive => "ReturnWithoutLive",
        ResponseWithoutLive => "ResponseWithoutLive",
        CallableTransferCandidate => "CallableTransferCandidate",
    }
}
fn obligation_query(
    store: &Store,
    a: &Value,
    op: &str,
    unit: &str,
    p: Profile,
    generation: i64,
    graph: &str,
) -> Result<Value> {
    let root = key(a, "site")?;
    let b = path_boundary(a)?;
    let path = digest(text(a, "wire_sha256")?)?;
    let expected = if op == "obligation_findings" {
        Some(digest(text(a, "obligation_sha256")?)?)
    } else {
        None
    };
    // Validate all arguments before any database access.
    let max_nodes = int(a, "max_nodes", 1, 128, Some(64))? as usize;
    let offset = int(a, "offset", 0, 4096, Some(0))? as usize;
    let limit = int(a, "limit", 1, 100, Some(30))? as usize;
    let inv = error_inventory_store::current_obligations(
        store,
        error_inventory_store::PathScope {
            unit,
            profile: p,
            generation,
            expected_graph: graph,
            root: &root,
            boundary: b,
        },
        path,
        expected,
    )?;
    let mut result = json!({"status":"MISSING","unit":unit,"profile":text(a,"profile")?,
        "generation":generation,"graph_sha256":graph,"wire_sha256":path,"site":key_json(&root),
        "boundary":text(a,"boundary")?,"complete":false,"proof_available":false,"unknown_remainder":true});
    let Some(inv) = inv else {
        return Ok(result);
    };
    result["status"] = json!("PARTIAL");
    result["obligation_sha256"] = json!(inv.wire_sha256());
    let slots:Vec<_>=inv.obligations().iter().enumerate().map(|(i,o)|{
        use crate::error_flow_reference::RecoverableEvent;
        json!({"slot":i,"event_node":inv.origin_nodes()[i],"nominal_digest":o.nominal,
            "original_channel":match o.channel{RecoverableEvent::Throw=>"THROW",RecoverableEvent::Raise=>"RAISE",RecoverableEvent::Err=>"ERR"}})
    }).collect();
    result["data"] = if op == "obligation_snapshot" {
        json!({"slots":slots,"identity":"WIRE_LOCAL_SLOT","producer_correspondence":"UNVERIFIED"})
    } else {
        let report = inv.report(max_nodes)?;
        let findings: Vec<_> = report
            .findings
            .iter()
            .map(|&f| obligation_finding_label(f))
            .collect();
        let witnesses = page(report.witnesses, offset, limit, |w| {
            json!({
                "finding":obligation_finding_label(w.finding),"slot":w.slot,
                "event_node":w.slot.map(|i|inv.origin_nodes()[i]),"node":w.node,
                "pending_slots":w.pending_slots,"claimed_slots":w.claimed_slots,
                "converted_slots":w.converted_slots,"node_count":w.node_count,"nodes":w.nodes,
                "witness_omitted_for_budget":w.nodes.is_none()
            })
        })?;
        json!({"slots":slots,"findings":findings,"witnesses":witnesses,
            "reachable_states":report.reachable_states,"possible_cycle":report.possible_cycle,
            "classification":"STRUCTURAL_CANDIDATES_ONLY","state_at_witness":"PRE_ACTION",
            "feasibility":"UNKNOWN","producer_correspondence":"UNVERIFIED","discharge_proof":"UNAVAILABLE"})
    };
    if result.to_string().len() > MAX_RESPONSE {
        return Err("obligation response exceeds budget; reduce limit or max_nodes".into());
    }
    Ok(result)
}

/// Local operator publication only. Never registered in the MCP operations.
pub fn publish_obligations_local(store: &mut Store, a: &Value, wire: &[u8]) -> Result<Value> {
    let fields = [
        "unit",
        "profile",
        "generation",
        "graph_sha256",
        "site",
        "boundary",
        "wire_sha256",
        "prior_obligation_sha256",
    ];
    let o = a
        .as_object()
        .ok_or("obligation publication request must be object")?;
    if o.len() != fields.len() || fields.iter().any(|k| !o.contains_key(*k)) {
        return Err("invalid obligation publication fields".into());
    }
    let unit = text(a, "unit")?;
    if unit.len() > 512 {
        return Err("unit path budget".into());
    }
    crate::facts::validate_unit_path(unit)?;
    let p = profile(text(a, "profile")?)?;
    let generation = int(a, "generation", 0, i64::MAX as u64, None)? as i64;
    let graph = digest(text(a, "graph_sha256")?)?;
    let root = key(a, "site")?;
    let b = path_boundary(a)?;
    let path = digest(text(a, "wire_sha256")?)?;
    let prior = if a["prior_obligation_sha256"].is_null() {
        None
    } else {
        Some(digest(text(a, "prior_obligation_sha256")?)?)
    };
    let r = error_inventory_store::publish_obligations(
        store,
        error_inventory_store::PathScope {
            unit,
            profile: p,
            generation,
            expected_graph: graph,
            root: &root,
            boundary: b,
        },
        path,
        prior,
        wire,
    )?;
    Ok(
        json!({"status":"PARTIAL","unit":unit,"profile":text(a,"profile")?,
        "generation":r.generation,"graph_sha256":graph,"wire_sha256":r.path_sha256,
        "obligation_sha256":r.obligation_sha256,"site":key_json(&root),"boundary":text(a,"boundary")?,
        "changed":r.changed,"complete":false,"proof_available":false,"unknown_remainder":true}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{facts::Unit, ingest::replace_unit};
    const UNIT: &str = "src/calls.atto";
    const SOURCE: &str = "fixture\n";
    fn setup() -> Store {
        let mut s = Store::open_memory().unwrap();
        let unit = Unit {
            path: UNIT.into(),
            sha256: crate::update::hex_sha256(SOURCE.as_bytes()),
            compiler: "test".into(),
            compiler_version: "1".into(),
            compiler_git_sha: None,
            outcome: "accepted".into(),
            diagnostic: None,
            lines: 1,
            dependencies: Vec::new(),
            records: vec![],
        };
        replace_unit(&mut s, &unit, Some(SOURCE), 8, 0).unwrap();
        s
    }
    #[test]
    fn discovery_pagination_and_graph_pins() {
        let mut s = setup();
        let mut a = json!({"op":"snapshot","unit":UNIT,"profile":"COMPATIBILITY"});
        assert_eq!(query(&s, &a).unwrap()["status"], "MISSING");
        let generation = s.generation().unwrap();
        let p = error_inventory_store::publish(
            &mut s,
            UNIT,
            Profile::Compatibility,
            generation,
            None,
            include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv"),
            include_bytes!("../tests/fixtures/error-calls-v1.tsv"),
        )
        .unwrap();
        let snap = query(&s, &a).unwrap();
        assert_eq!(snap["graph_sha256"], p.graph_sha256);
        assert_eq!(snap["proof_available"], false);
        a["op"] = json!("sites");
        a["generation"] = json!(generation);
        a["graph_sha256"] = json!(p.graph_sha256);
        a["limit"] = json!(2);
        let r = query(&s, &a).unwrap();
        assert_eq!(r["data"]["items"].as_array().unwrap().len(), 2);
        assert_eq!(r["data"]["next_offset"], 2);
        let root = r["data"]["items"][0]["key"].clone();
        a["op"] = json!("origins");
        a["site"] = root;
        let r = crate::mcp::call_tool(&s, None, TOOL, &a).unwrap();
        assert_eq!(r["data"]["candidate_count"], 2);
        assert_eq!(r["unknown_remainder"], true);
        a["graph_sha256"] = json!("0".repeat(64));
        assert!(query(&s, &a).is_err());
    }
    #[test]
    fn reject_untyped_and_unexpected_requests() {
        let s = setup();
        for a in [
            json!({"op":"snapshot","unit":UNIT,"profile":"COMPATIBILITY","sql":"SELECT 1"}),
            json!({"op":"snapshot","unit":UNIT,"profile":"STRICT","generation":0}),
            json!({"op":"publish","unit":UNIT,"profile":"STRICT"}),
            json!({"op":"snapshot","unit":"../a","profile":"STRICT"}),
            json!({"op":"sites","unit":UNIT,"profile":"STRICT","generation":1}),
            json!({"op":"sites","unit":UNIT,"profile":"STRICT","generation":-1,"graph_sha256":"0".repeat(64)}),
        ] {
            assert!(query(&s, &a).is_err(), "{a}");
        }
        assert!(key(
            &json!({"site":{"snapshot":"0".repeat(64),"module":0,"declaration":0,"node":4096}}),
            "site"
        )
        .is_err());
        assert!(int(&json!({"limit":1.5}), "limit", 1, 100, None).is_err());
        assert!(int(&json!({"limit":0}), "limit", 1, 100, None).is_err());
        assert!(page(vec![1], 2, 1, |n| json!(n)).is_err());
    }

    #[test]
    fn fixture_queries_all_operations_and_stale_replacement() {
        let mut s = setup();
        let generation = s.generation().unwrap();
        let sites = include_bytes!("../tests/fixtures/error-calls-sites-v1.tsv");
        let calls = include_bytes!("../tests/fixtures/error-calls-v1.tsv");
        let p = error_inventory_store::publish(
            &mut s,
            UNIT,
            Profile::Compatibility,
            generation,
            None,
            sites,
            calls,
        )
        .unwrap();
        let base = json!({"op":"sites","unit":UNIT,"profile":"COMPATIBILITY",
            "generation":generation,"graph_sha256":p.graph_sha256});
        let all = query(&s, &base).unwrap()["data"]["items"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(all.len(), 9);
        let mut gaps = base.clone();
        gaps["op"] = json!("coverage_gaps");
        let result = query(&s, &gaps).unwrap();
        let items = result["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 6);
        assert_eq!(items[0]["reason"], "CALL_CONTEXT_OR_OPERAND_UNVERIFIED");
        assert_eq!(
            items[1]["reason"],
            "TRAP_CONVERSION_AND_OBLIGATION_UNVERIFIED"
        );
        assert_eq!(items[5]["reason"], "AWAIT_JOIN_OUTCOME_UNVERIFIED");
        assert_eq!(result["unknown_remainder"], true);
        assert_eq!(result["proof_available"], false);
        for (op, idx, count) in [
            ("origins", 0, 2),
            ("call_origins", 2, 1),
            ("selected_call", 2, 1),
            ("callers", 6, 1),
            ("origin_calls", 7, 3),
            ("destinations", 4, 0),
        ] {
            let mut a = base.clone();
            a["op"] = json!(op);
            a["site"] = all[idx]["key"].clone();
            let r = query(&s, &a).unwrap();
            assert_eq!(r["data"]["candidate_count"], count, "{op}");
            assert_eq!(r["complete"], false);
            assert_eq!(r["proof_available"], false);
            assert_eq!(r["unknown_remainder"], true);
        }
        let mut a = base.clone();
        a["op"] = json!("handlers");
        a["site"] = all[7]["key"].clone();
        assert_eq!(
            query(&s, &a).unwrap()["data"]["paths"][0]["end"],
            "NON_ORDINARY"
        );
        a["op"] = json!("witness");
        a["site"] = all[1]["key"].clone();
        a["origin"] = all[7]["key"].clone();
        assert_eq!(
            query(&s, &a).unwrap()["data"]["links"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        a["op"] = json!("sources");
        a.as_object_mut().unwrap().remove("origin");
        assert!(query(&s, &a).is_err()); // fixture has no catch
        let changed = std::str::from_utf8(calls)
            .unwrap()
            .replace("C\t0\t0\t2\t0\t2\tTRAP\n", "")
            .replace("Z\t3", "Z\t2");
        error_inventory_store::publish(
            &mut s,
            UNIT,
            Profile::Compatibility,
            generation,
            Some(&p.graph_sha256),
            sites,
            changed.as_bytes(),
        )
        .unwrap();
        assert!(query(&s, &base).is_err());
        assert!(crate::mcp::tools()
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == TOOL));
    }

    #[test]
    fn schema_branches_match_closed_operation_fields() {
        let branches = schema_branches();
        assert_eq!(branches.len(), OPS.len());
        for (op, b) in OPS.iter().zip(branches.iter()) {
            assert_eq!(b["properties"]["op"]["const"], *op);
            assert_eq!(b["additionalProperties"], false);
            let props = b["properties"].as_object().unwrap();
            assert_eq!(
                props.len(),
                BASE_FIELDS.len() + fields_for(op).unwrap().len()
            );
            for field in BASE_FIELDS.iter().chain(fields_for(op).unwrap().iter()) {
                assert!(props.contains_key(*field), "{op}/{field}");
            }
            assert_eq!(b["required"], json!(required_for(op)));
        }
    }

    #[test]
    fn lexical_catch_forward_reverse_and_handler_candidates_are_partial() {
        let mut s = setup();
        let path = "src/probe.atto";
        let unit = Unit {
            path: path.into(),
            sha256: crate::update::hex_sha256(SOURCE.as_bytes()),
            compiler: "test".into(),
            compiler_version: "1".into(),
            compiler_git_sha: None,
            outcome: "accepted".into(),
            diagnostic: None,
            lines: 1,
            dependencies: Vec::new(),
            records: vec![],
        };
        replace_unit(&mut s, &unit, Some(SOURCE), 8, 0).unwrap();
        let generation = s.generation().unwrap();
        let sites = include_bytes!("../tests/fixtures/error-sites-v1.tsv");
        let calls = format!(
            "atto-error-calls-v1\t{}\tPARTIAL\nZ\t0\n",
            crate::update::hex_sha256(sites)
        );
        let p = error_inventory_store::publish(
            &mut s,
            path,
            Profile::Compatibility,
            generation,
            None,
            sites,
            calls.as_bytes(),
        )
        .unwrap();
        let mut a = json!({"op":"sites","unit":path,"profile":"COMPATIBILITY",
            "generation":generation,"graph_sha256":p.graph_sha256});
        let all = query(&s, &a).unwrap()["data"]["items"]
            .as_array()
            .unwrap()
            .clone();
        a["op"] = json!("destinations");
        a["site"] = all[3]["key"].clone();
        let r = query(&s, &a).unwrap();
        assert_eq!(r["data"]["items"][0], all[4]["key"]);
        assert_eq!(r["unknown_remainder"], true);
        a["op"] = json!("sources");
        a["site"] = all[4]["key"].clone();
        assert_eq!(query(&s, &a).unwrap()["data"]["items"][0], all[3]["key"]);
        a["op"] = json!("catch_origins");
        let r = query(&s, &a).unwrap();
        assert_eq!(r["data"]["items"][0], all[3]["key"]);
        assert_eq!(r["data"]["candidate_count"], 1);
        assert_eq!(r["data"]["nominal_match"], "UNKNOWN");
        assert_eq!(r["data"]["conditional_on_prior_catches_declining"], true);
        assert_eq!(r["unknown_remainder"], true);
        assert_eq!(r["proof_available"], false);
        assert_eq!(crate::mcp::call_tool(&s, None, TOOL, &a).unwrap(), r);
        a["op"] = json!("catch_witness");
        a["origin"] = all[3]["key"].clone();
        let w = query(&s, &a).unwrap();
        assert_eq!(w["data"]["links"], json!([]));
        assert_eq!(w["data"]["nominal_match"], "UNKNOWN");
        assert_eq!(w["unknown_remainder"], true);
        a.as_object_mut().unwrap().remove("origin");
        a["op"] = json!("handlers");
        a["site"] = all[3]["key"].clone();
        let r = query(&s, &a).unwrap();
        assert_eq!(
            r["data"]["paths"][0]["handlers"][0]["nominal_match"],
            "UNKNOWN"
        );
        assert_eq!(r["data"]["paths"][0]["end"], "NO_KNOWN_CALLER");
        assert_eq!(r["proof_available"], false);
    }
}
