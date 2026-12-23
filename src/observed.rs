//! Runtime-informed static queries: static facts joined to AttoCoverage
//! evidence (`ATTACH ... AS runtime`) through exact compiler-issued keys.
//!
//! Evidence comes only from coverage maps whose `static_manifest_sha256`
//! equals this index's current manifest, so evidence from a different build
//! never counts. Each statement is labelled:
//!
//! * `OBSERVED`: an eligible run (complete, passing, loss-free) executed it;
//! * `NOT_OBSERVED`: instrumented in an eligible map, never executed;
//! * `UNKNOWN`: no instrumented site at that line in any eligible map.
//!
//! `NOT_OBSERVED` is never `UNREACHABLE`: absence of evidence is not proof.
//! The slices are coverage-constrained *static* slices. Counters carry no
//! order, so this is not a dynamic (per-execution) slice.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::query::{Index, Target};
use crate::Result;

/// semantic_id -> executed in any eligible run of a manifest-matched map.
pub struct Observations {
    pub covered: BTreeMap<String, bool>,
    pub maps: Vec<String>,
    pub manifest: String,
}

impl<'a> Index<'a> {
    fn sv(r: &serde_json::Map<String, Value>, k: &str) -> String {
        r.get(k).and_then(Value::as_str).unwrap_or("").to_string()
    }

    pub fn observations(&self) -> Result<Observations> {
        let attached = self.all(
            "SELECT name FROM pragma_database_list WHERE name='runtime'",
            &[],
        )?;
        if attached.is_empty() {
            return Err("no runtime evidence attached (serve --mcp --attach runtime=.atto/index/runtime.sqlite)".into());
        }
        let manifest = crate::coverage::manifest(self.conn)?;
        let maps: Vec<String> = self
            .all("SELECT map_id FROM runtime.cov_index_maps_v1 WHERE static_manifest_sha256=?1 ORDER BY map_id", &[&manifest])?
            .iter()
            .map(|r| Self::sv(r, "map_id"))
            .collect();
        let mut covered = BTreeMap::new();
        for r in self.all(
            "SELECT s.semantic_id sid, MAX(s.covered) cov FROM runtime.cov_index_sites_v1 s
             JOIN runtime.cov_index_maps_v1 m ON m.map_id=s.map_id
             WHERE m.static_manifest_sha256=?1 GROUP BY s.semantic_id",
            &[&manifest],
        )? {
            covered.insert(
                Self::sv(&r, "sid"),
                r.get("cov").and_then(Value::as_i64).unwrap_or(0) == 1,
            );
        }
        Ok(Observations {
            covered,
            maps,
            manifest,
        })
    }

    fn key_status(obs: &Observations, keys: &[String]) -> &'static str {
        if keys.iter().any(|k| obs.covered.get(k) == Some(&true)) {
            "OBSERVED"
        } else if keys.iter().any(|k| obs.covered.contains_key(k)) {
            "NOT_OBSERVED"
        } else {
            "UNKNOWN"
        }
    }

    /// Evidence for the statement site(s) at `unit:line`.
    fn line_status(
        &self,
        obs: &Observations,
        unit: &str,
        line: i64,
    ) -> Result<(&'static str, Vec<String>)> {
        let keys: Vec<String> = self
            .all("SELECT s.key FROM site_keys s JOIN units u ON u.id=s.unit_id WHERE u.path=?1 AND s.line=?2", &[&unit, &line])?
            .iter()
            .map(|r| Self::sv(r, "key"))
            .collect();
        if keys.is_empty() {
            // A declaration line has no statement site; use the function-entry probe.
            let fkeys: Vec<String> = self
                .all("SELECT f.key FROM functions f JOIN units u ON u.id=f.unit_id WHERE u.path=?1 AND f.line=?2", &[&unit, &line])?
                .iter()
                .map(|r| Self::sv(r, "key"))
                .collect();
            return Ok((Self::key_status(obs, &fkeys), fkeys));
        }
        Ok((Self::key_status(obs, &keys), keys))
    }

    /// Static slice with each statement labelled by runtime evidence.
    pub fn observed_slice(
        &self,
        at: &str,
        backward: bool,
        max_depth: usize,
        limit: usize,
    ) -> Result<Value> {
        let obs = self.observations()?;
        let mut v = self.slice(at, backward, max_depth, limit)?;
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        if let Some(stmts) = v.get_mut("statements").and_then(Value::as_array_mut) {
            for s in stmts.iter_mut() {
                let at = s["at"].as_str().unwrap_or("").to_string();
                let Some((unit, line)) = at.rsplit_once(':') else {
                    continue;
                };
                let line: i64 = line.parse().unwrap_or(0);
                let (status, keys) = self.line_status(&obs, unit, line)?;
                *counts.entry(status).or_default() += 1;
                s["evidence"] = json!(status);
                s["site_keys"] = json!(keys);
            }
        }
        v["slice_kind"] = json!("coverage-constrained static slice");
        v["evidence_counts"] = json!(counts);
        v["evidence_maps"] = json!(obs.maps);
        v["evidence_legend"] = json!({
            "OBSERVED": "executed by an eligible run of a map bound to this index's manifest",
            "NOT_OBSERVED": "instrumented but never executed; NOT proof of unreachability",
            "UNKNOWN": "no instrumented site here in any eligible map",
        });
        Ok(v)
    }

    /// Why did this line not execute in the observed runs?
    pub fn explain_non_execution(&self, at: &str) -> Result<Value> {
        let obs = self.observations()?;
        let target = self
            .resolve(at)?
            .into_iter()
            .next()
            .ok_or_else(|| format!("no indexed entity matches '{at}'"))?;
        let Target::Location { unit, line, .. } = target else {
            return Err("explain_non_execution needs a file.atto:LINE location".into());
        };
        let (status, keys) = self.line_status(&obs, &unit, line)?;
        let func = self.function_at(&unit, line)?;
        let fn_status = match &func {
            Some(f) => Self::key_status(&obs, std::slice::from_ref(f)),
            None => "UNKNOWN",
        };
        // Guard chain, outermost first, with whether each guarded region ever ran.
        let mut chain = Vec::new();
        let mut blocking: Option<Value> = None;
        let mut parent_ran = fn_status == "OBSERVED";
        if let Some(g) = self.guard_at(&unit, line)? {
            for r in self.guard_chain(&g)? {
                let gk = Self::sv(&r, "key");
                let inside: Vec<String> = self
                    .all("SELECT key FROM site_keys WHERE guard=?1", &[&gk])?
                    .iter()
                    .map(|x| Self::sv(x, "key"))
                    .collect();
                let arm = Self::key_status(&obs, &inside);
                let conds = self.conditions_for_guard(Some(&gk))?;
                // conditions_for_guard returns the whole chain; keep this guard's own requirement(s).
                let own: Vec<Value> = conds
                    .into_iter()
                    .filter(|c| {
                        c["guard"].as_str() == Some(gk.as_str())
                            || r.get("negates")
                                .and_then(Value::as_str)
                                .is_some_and(|n| c["guard"].as_str().is_some_and(|g| n.contains(g)))
                    })
                    .collect();
                let entry = json!({"guard": gk, "form": Self::sv(&r, "form"), "line": r.get("line"),
                    "requires": own, "region_evidence": arm});
                if blocking.is_none() && parent_ran && arm == "NOT_OBSERVED" {
                    blocking = Some(entry.clone());
                }
                parent_ran = arm == "OBSERVED";
                chain.push(entry);
            }
        }
        // If the function itself never ran, its call sites are the next question.
        let mut callers = Vec::new();
        if let Some(f) = &func {
            if fn_status != "OBSERVED" {
                for c in self.all("SELECT c.fn, c.line, u.path unit FROM calls c JOIN units u ON u.id=c.unit_id WHERE c.callee=?1 ORDER BY u.path, c.line", &[f])? {
                    let (cu, cl) = (Self::sv(&c, "unit"), c.get("line").and_then(Value::as_i64).unwrap_or(0));
                    let (cs, _) = self.line_status(&obs, &cu, cl)?;
                    callers.push(json!({"caller": Self::sv(&c, "fn"), "at": format!("{cu}:{cl}"), "call_site_evidence": cs}));
                }
            }
        }
        let verdict = match (status, fn_status, &blocking) {
            ("OBSERVED", _, _) => "this line was executed in the observed runs".to_string(),
            (_, "NOT_OBSERVED", _) if callers.iter().all(|c| c["call_site_evidence"] != "OBSERVED") =>
                "the enclosing function was never entered: no observed call site reaches it".to_string(),
            (_, "NOT_OBSERVED", _) => "the enclosing function was never entered although a call site line was observed (the call may sit in an unexecuted branch of that line)".to_string(),
            (_, _, Some(b)) => format!("the function ran, but the guarded region at line {} never did: its condition was never satisfied in the observed runs", b["line"]),
            ("UNKNOWN", _, _) => "no runtime evidence for this line (not instrumented in any eligible map)".to_string(),
            _ => "the enclosing region ran but this statement did not (an earlier return, throw or loop exit)".to_string(),
        };
        Ok(json!({
            "at": format!("{unit}:{line}"), "text": self.line_text(&unit, line)?,
            "evidence": status, "site_keys": keys,
            "function": func, "function_evidence": fn_status,
            "guard_chain": chain, "blocking_guard": blocking, "callers": callers,
            "verdict": verdict, "evidence_maps": obs.maps,
            "caveat": "derived from execution counters of eligible runs; NOT_OBSERVED is not unreachable, and counters carry no ordering",
        }))
    }
}
