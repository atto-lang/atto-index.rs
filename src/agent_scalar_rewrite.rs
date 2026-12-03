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


/// Correlate compiler-declared resolved call sites and recompute their closure.
/// Never infer absence of effects, termination or complete source semantics.
pub fn correlate_footprint(r:&Value)->Result<Value>{
    use std::collections::{BTreeMap,BTreeSet};
    exact(r,&["source","expected","receipt"])?;
    if serde_json::to_vec(r).map_err(err)?.len()>MAX_REQUEST{return Err("footprint request exceeds limit".into());}
    let source=r["source"].as_str().ok_or("expected source")?;
    if source.len()>65536||source.contains('\0')||source.starts_with('\u{feff}'){return Err("invalid source".into());}
    let e=&r["expected"];let p=&r["receipt"];
    exact(e,&["unit","compiler","compiler_version","compiler_git_sha","backend","target","source_sha256","cfg_sha256","guest_sha256","receipt_sha256"])?;
    exact(p,&["schema","mode","unit","compiler","compiler_version","compiler_git_sha","backend","target","source_sha256","cfg_sha256","guest_sha256","callables","compliance","can_apply_fixes","can_skip_tests","merge_eligible"])?;
    for k in IDENTITY{text(&e[*k])?;if e[*k]!=p[*k]{return Err("identity mismatch".into());}}
    let unit=text(&e["unit"])?;
    if unit.contains(':')||unit.contains('\\')||unit.split('/').any(|s|s.is_empty()||s=="."||s==".."){return Err("invalid unit".into());}
    hex(&e["compiler_git_sha"],&[40,64])?;
    for k in ["source_sha256","cfg_sha256","guest_sha256"]{
        hex(&e[k],&[64])?;if e[k]!=p[k]{return Err("artifact mismatch".into());}
    }
    hex(&e["receipt_sha256"],&[64])?;
    let receipt_sha=hash(&serde_json::to_vec(p).map_err(err)?);
    if e["receipt_sha256"]!=receipt_sha.as_str()||e["source_sha256"]!=hash(source.as_bytes()).as_str()
        ||p["schema"]!="atto-scalar-call-footprint-v1"||p["mode"]!="closed-browser-posix-v1"
        ||p["compiler"]!="atto-source.rs"||p["backend"]!="wasm"||p["target"]!="wasm32-browser"||p["compliance"]!="NOT_VERIFIED"{
        return Err("footprint profile or digest mismatch".into());
    }
    for k in ["can_apply_fixes","can_skip_tests","merge_eligible"]{if p[k]!=false{return Err("unsupported authority".into());}}
    fn name(v:&Value)->Result<&str>{
        let n=text(v)?;
        if n.len()>128||!n.bytes().enumerate().all(|(i,c)|c.is_ascii_alphabetic()||c==b'_'||(i>0&&c.is_ascii_digit())){return Err("invalid callable name".into());}
        Ok(n)
    }
    fn block(v:&Value)->Result<u64>{
        let s=text(v)?;let n=s.strip_prefix('b').and_then(|v|v.parse::<u64>().ok()).ok_or("invalid block")?;
        if n>=128||format!("b{n}")!=s{return Err("invalid block".into());}Ok(n)
    }
    fn scalar(v:&Value)->bool{matches!(v.as_str(),Some("int"|"bool"))}
    let rows=p["callables"].as_array().ok_or("expected callable rows")?;
    if rows.is_empty()||rows.len()>65||serde_json::to_vec(rows).map_err(err)?.len()>262144{return Err("callable budget".into());}
    let mut by_name=BTreeMap::new();let mut previous=None;let mut total=0usize;
    for row in rows{
        exact(row,&["name","params","ret","calls","reachable_callables","checked_arithmetic_sites","loop_sites","transitive_checked_arithmetic","transitive_loop","self_reachable","returns"])?;
        let n=name(&row["name"])?;
        if previous.is_some_and(|old|old>=n){return Err("unordered callable names".into());}previous=Some(n);
        let params=row["params"].as_array().ok_or("expected params")?;
        if params.len()>16||params.iter().any(|v|!scalar(v))||!scalar(&row["ret"]){return Err("non-scalar signature".into());}
        if n=="main"&&(!params.is_empty()||row["ret"]!="int"){return Err("invalid main".into());}
        let calls=row["calls"].as_array().ok_or("expected calls")?;
        let mut edges=BTreeSet::new();let mut values=BTreeSet::new();let mut prev=None;
        for call in calls{
            exact(call,&["block","value","target"])?;
            let b=block(&call["block"])?;let v=call["value"].as_u64().filter(|v|*v<65536).ok_or("invalid SSA id")?;
            if prev.is_some_and(|old|old>=(b,v))||!values.insert(v){return Err("duplicate or unordered call site".into());}
            prev=Some((b,v));edges.insert(name(&call["target"])?);
        }
        let returns=row["returns"].as_array().ok_or("expected returns")?;
        if returns.is_empty()||returns.len()>128{return Err("return budget".into());}
        let mut prev=None;
        for ret in returns{
            exact(ret,&["block","destination"])?;
            let b=block(&ret["block"])?;
            if prev.is_some_and(|old|old>=b)||ret["destination"]!=n{return Err("invalid local return destination".into());}prev=Some(b);
        }
        let arithmetic=row["checked_arithmetic_sites"].as_u64().filter(|n|*n<=16384).ok_or("arithmetic site budget")?;
        let loops=row["loop_sites"].as_u64().filter(|n|*n<=128).ok_or("loop site budget")?;
        total=total.checked_add(calls.len()+returns.len()+arithmetic as usize+loops as usize).ok_or("footprint budget overflow")?;
        if total>16384{return Err("footprint site budget".into());}
        by_name.insert(n,(row,edges,arithmetic>0,loops>0));
    }
    if !by_name.contains_key("main"){return Err("missing main".into());}
    for (n,(row,edges,arithmetic,loops)) in &by_name{
        let mut reached=BTreeSet::new();let mut pending=edges.iter().copied().collect::<Vec<_>>();
        let mut ar=*arithmetic;let mut lp=*loops;
        while let Some(t)=pending.pop(){
            if reached.insert(t){
                let (_,next,a,l)=by_name.get(t).ok_or("unknown resolved callee")?;
                ar|=*a;lp|=*l;pending.extend(next.iter().copied());
            }
        }
        let declared=row["reachable_callables"].as_array().ok_or("expected reachable callables")?;
        if declared.len()!=reached.len()||declared.iter().zip(reached.iter()).any(|(v,t)|v.as_str()!=Some(*t))
            ||row["transitive_checked_arithmetic"]!=ar||row["transitive_loop"]!=lp||row["self_reachable"]!=reached.contains(n){
            return Err("contradictory call closure or hazards".into());
        }
    }
    Ok(json!({"schema":"atto-agent-scalar-call-footprint-correlation-v1","state":"DECLARED_FOOTPRINT_MATCH",
        "receipt_sha256":receipt_sha,"source_sha256":p["source_sha256"],"cfg_sha256":p["cfg_sha256"],"guest_sha256":p["guest_sha256"],
        "callables":rows,"producer_authenticated":false,"semantic_equivalence_verified":false,
        "compliance":"NOT_VERIFIED","can_apply_fixes":false,"can_skip_tests":false,"merge_eligible":false,
        "scope":"declared closed scalar call graph and syntactic hazard closure only; no purity, termination or ownership proof"}))
}
pub fn correlate_footprint_json(input:&str)->Result<Value>{
    if input.len()>MAX_REQUEST{return Err("footprint request exceeds limit".into());}
    correlate_footprint(&crate::strict_json::parse(input).map_err(err)?)
}
