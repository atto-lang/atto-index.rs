//! Read-only correlation of declared scalar rewrite comparison, not a proof.
use crate::{err,Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
const MAX_REQUEST:usize=512*1024;
const IDENTITY:&[&str]=&["unit","compiler","compiler_version","compiler_git_sha","backend","target"];
fn exact(v:&Value,keys:&[&str])->Result<()> {
    let o=v.as_object().ok_or("expected object")?;
    if o.len()!=keys.len()||keys.iter().any(|k|!o.contains_key(*k)){return Err("unexpected or missing fields".into());}
    Ok(())
}
fn hash(b:&[u8])->String{format!("{:x}",Sha256::digest(b))}
fn text(v:&Value)->Result<&str>{
    let s=v.as_str().ok_or("expected string")?;
    if s.is_empty()||s.len()>512||s.chars().any(char::is_control){return Err("invalid identity".into());}
    Ok(s)
}
fn hex(v:&Value,lengths:&[usize])->Result<()>{
    let s=text(v)?;
    if !lengths.contains(&s.len())||!s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))||s.bytes().all(|b|b==b'0'){
        return Err("invalid digest".into());
    }
    Ok(())
}
pub fn correlate(r:&Value)->Result<Value>{
    exact(r,&["before_source","after_source","expected","receipt"])?;
    if serde_json::to_vec(r).map_err(err)?.len()>MAX_REQUEST{return Err("rewrite request exceeds limit".into());}
    let a=r["before_source"].as_str().ok_or("expected before source")?;
    let b=r["after_source"].as_str().ok_or("expected after source")?;
    if a==b||a.len()>65536||b.len()>65536||a.contains('\0')||b.contains('\0')||a.starts_with('\u{feff}')||b.starts_with('\u{feff}'){
        return Err("invalid source pair".into());
    }
    let e=&r["expected"];let p=&r["receipt"];
    exact(e,&["unit","compiler","compiler_version","compiler_git_sha","backend","target","receipt_sha256"])?;
    exact(p,&["schema","mode","unit","compiler","compiler_version","compiler_git_sha","backend","target",
        "before_source_sha256","after_source_sha256","before_cfg_sha256","after_cfg_sha256","before_guest_sha256","after_guest_sha256",
        "cfg_equal","guest_equal","state","compliance","can_apply_fixes","can_skip_tests","merge_eligible"])?;
    for k in IDENTITY { text(&e[*k])?;if e[*k]!=p[*k]{return Err("compiler or unit mismatch".into());}}
    let unit=text(&e["unit"])?;
    if unit.contains(':')||unit.contains('\\')||unit.split('/').any(|s|s.is_empty()||s=="."||s==".."){return Err("invalid unit".into());}
    hex(&e["compiler_git_sha"],&[40,64])?;
    hex(&e["receipt_sha256"],&[64])?;
    let receipt_sha=hash(&serde_json::to_vec(p).map_err(err)?);
    if e["receipt_sha256"]!=receipt_sha.as_str()||p["schema"]!="atto-scalar-rewrite-comparison-v1"
        ||p["mode"]!="closed-browser-posix-v1"||p["compiler"]!="atto-source.rs"||p["backend"]!="wasm"||p["target"]!="wasm32-browser"
        ||p["compliance"]!="NOT_VERIFIED"||p["before_source_sha256"]!=hash(a.as_bytes()).as_str()
        ||p["after_source_sha256"]!=hash(b.as_bytes()).as_str(){
        return Err("source, receipt, profile or compliance mismatch".into());
    }
    for k in ["before_source_sha256","after_source_sha256","before_cfg_sha256","after_cfg_sha256","before_guest_sha256","after_guest_sha256"]{hex(&p[k],&[64])?;}
    for k in ["can_apply_fixes","can_skip_tests","merge_eligible"]{if p[k]!=false{return Err("unsupported authority".into());}}
    let cfg=p["before_cfg_sha256"]==p["after_cfg_sha256"];
    let guest=p["before_guest_sha256"]==p["after_guest_sha256"];
    let state=if cfg&&guest{"IDENTICAL_PROJECTION_AND_GUEST"}else{"DIFFERENT_PROJECTION_OR_GUEST"};
    if p["cfg_equal"]!=cfg||p["guest_equal"]!=guest||p["state"]!=state{return Err("contradictory comparison".into());}
    Ok(json!({"schema":"atto-agent-scalar-rewrite-correlation-v1","state":"DECLARED_COMPARISON_MATCH",
        "declared_comparison":state,"cfg_equal":cfg,"guest_equal":guest,"receipt_sha256":receipt_sha,
        "before_source_sha256":p["before_source_sha256"],"after_source_sha256":p["after_source_sha256"],
        "producer_authenticated":false,"execution_independently_verified":false,"semantic_equivalence_verified":false,
        "compliance":"NOT_VERIFIED","can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false,
        "scope":"declared closed scalar projection and guest identity only; no proof of equivalence or authorized mutation"}))
}
pub fn correlate_json(input:&str)->Result<Value>{
    if input.len()>MAX_REQUEST{return Err("rewrite request exceeds limit".into());}
    correlate(&crate::strict_json::parse(input).map_err(err)?)
}


fn outcome(v:&Value)->Result<()> {
    match v["kind"].as_str(){
        Some("returned")=>{
            exact(v,&["kind","value"])?;
            let raw=v["value"].as_str().ok_or("expected canonical i64 string")?;
            if raw.len()>20 || raw.parse::<i64>().ok().map(|n|n.to_string()).as_deref()!=Some(raw){
                return Err("invalid i64 outcome".into());
            }
        }
        Some("panic")=>{
            exact(v,&["kind","code"])?;
            if !v["code"].as_u64().is_some_and(|n|n>0&&n<=i32::MAX as u64){return Err("invalid panic code".into());}
        }
        _=>return Err("unsupported runtime outcome".into())
    }
    Ok(())
}

/// Only correlation: the external observer and independent oracle are not authenticated.
pub fn correlate_runtime(r:&Value)->Result<Value>{
    exact(r,&["comparison_request","expected","observation"])?;
    if serde_json::to_vec(r).map_err(err)?.len()>MAX_REQUEST{return Err("runtime request exceeds limit".into());}
    let cmp=&r["comparison_request"];
    let correlated=correlate(cmp)?;
    let receipt=&cmp["receipt"];
    let e=&r["expected"];let o=&r["observation"];
    exact(e,&["case_id","compiler_sha256","runtime","before","after","observation_sha256"])?;
    exact(o,&["schema","case_id","compiler_sha256","runtime","comparison_sha256","before","after",
        "same_observed_outcome","compliance","portable_attestation","can_apply_fixes","can_skip_tests","merge_eligible"])?;
    hex(&e["compiler_sha256"],&[64])?;hex(&e["observation_sha256"],&[64])?;
    let case=text(&e["case_id"])?;
    if case.len()>64||!case.as_bytes()[0].is_ascii_lowercase()||
        !case.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||c==b'-'){
        return Err("invalid case id".into());
    }
    let runtime=&e["runtime"];
    exact(runtime,&["engine","node","v8","timeout_ms"])?;
    text(&runtime["node"])?;text(&runtime["v8"])?;
    if runtime["engine"]!="node-wasm"||runtime["timeout_ms"].as_u64()!=Some(3000){
        return Err("unsupported runtime profile".into());
    }
    let observed_sha=hash(&serde_json::to_vec(o).map_err(err)?);
    if o["schema"]!="atto-scalar-runtime-observation-v1"||o["compliance"]!="NOT_VERIFIED"
        ||o["case_id"]!=e["case_id"]||o["compiler_sha256"]!=e["compiler_sha256"]
        ||o["runtime"]!=*runtime||o["comparison_sha256"]!=correlated["receipt_sha256"]
        ||e["observation_sha256"]!=observed_sha.as_str(){
        return Err("runtime identity or receipt mismatch".into());
    }
    for k in ["portable_attestation","can_apply_fixes","can_skip_tests","merge_eligible"]{
        if o[k]!=false{return Err("unsupported runtime authority".into());}
    }
    for side in ["before","after"]{
        let witness=&o[side];
        exact(witness,&["source_sha256","guest_sha256","expected","observed"])?;
        outcome(&e[side])?;outcome(&witness["expected"])?;outcome(&witness["observed"])?;
        let source=format!("{side}_source_sha256");let guest=format!("{side}_guest_sha256");
        if witness["source_sha256"]!=receipt[source.as_str()]||witness["guest_sha256"]!=receipt[guest.as_str()]
            ||witness["expected"]!=e[side]||witness["observed"]!=e[side]{
            return Err("runtime artifact or independent oracle mismatch".into());
        }
    }
    let same=o["before"]["observed"]==o["after"]["observed"];
    if o["same_observed_outcome"]!=same{return Err("contradictory runtime equality".into());}
    // Fresh deterministic no-import instances of identical bytes must not
    // claim contradictory observed outcomes within this fixed runtime profile.
    if receipt["guest_equal"]==true && !same{return Err("identical guest claims contradictory outcomes".into());}
    Ok(json!({"schema":"atto-agent-scalar-runtime-correlation-v1",
        "state":"DECLARED_RUNTIME_OBSERVATION_MATCH","case_id":case,
        "observation_sha256":observed_sha,"comparison_sha256":correlated["receipt_sha256"],
        "before":o["before"],"after":o["after"],"same_observed_outcome":same,
        "producer_authenticated":false,"execution_independently_verified":false,
        "semantic_equivalence_verified":false,"compliance":"NOT_VERIFIED",
        "can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false,
        "scope":"one declared before/after runtime witness; not a proof or portable attestation"}))
}
pub fn correlate_runtime_json(input:&str)->Result<Value>{
    if input.len()>MAX_REQUEST{return Err("runtime request exceeds limit".into());}
    correlate_runtime(&crate::strict_json::parse(input).map_err(err)?)
}
