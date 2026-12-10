//! Canonical checked-census admission. Diagnostic-only, no site mapping or runtime proof.
//! The independent expected pin is derived by the store, not by the received envelope.
use crate::Result;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const PIN: &[&str] = &["producer","compiler","source","guest","graph","generation","unit","profile","function_index"];
const ROOT: &[&str] = &["pin","nodes","catches","events","opaque_regions"];
const NODE: &[&str] = &["kind","targets"];
const CATCH: &[&str] = &["ordinal","saved_slot","snapshot_slot","outer_catch"];
const EVENT: &[&str] = &["ordinal","kind","catch_candidate","operand","handle_slot"];
fn object(v:&Value,keys:&[&str])->Result<()> {
    let m=v.as_object().ok_or("expected census object")?;
    if m.len()!=keys.len()||keys.iter().any(|k|!m.contains_key(*k)){return Err("unexpected census fields".into());}
    Ok(())
}
fn text<'a>(v:&'a Value,k:&str)->Result<&'a str>{v[k].as_str().ok_or_else(||format!("invalid census {k}"))}
fn number(v:&Value,max:u64)->Result<u64>{v.as_u64().filter(|n|*n<=max).ok_or_else(||"invalid census integer".into())}
fn optional(v:&Value,max:u64)->Result<Option<u64>>{if v.is_null(){Ok(None)}else{number(v,max).map(Some)}}
fn array<'a>(v:&'a Value,max:usize)->Result<&'a [Value]>{
    let a=v.as_array().ok_or("expected census array")?;
    if a.len()>max{return Err("census array budget".into());}
    Ok(a)
}
pub(crate) fn hex(s:&str,len:usize)->bool{
    s.len()==len&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
}
fn ordered(v:&Value,keys:&[&str])->String{
    format!("{{{}}}",keys.iter().map(|k|format!("\"{}\":{}",k,v[*k])).collect::<Vec<_>>().join(","))
}
fn ordered_array(v:&Value,keys:&[&str])->String{
    format!("[{}]",v.as_array().expect("validated array").iter().map(|x|ordered(x,keys)).collect::<Vec<_>>().join(","))
}
// Only called after structural validation. Compare exact ASCII bytes to the
// Rust producer's fixed key order. Duplicate JSON keys cannot survive this check.
fn canonical(v:&Value)->String{
    format!("{{\"pin\":{},\"nodes\":{},\"catches\":{},\"events\":{},\"opaque_regions\":{}}}",
        ordered(&v["pin"],PIN),ordered_array(&v["nodes"],NODE),ordered_array(&v["catches"],CATCH),
        ordered_array(&v["events"],EVENT),v["opaque_regions"])
}
pub(crate) fn decode(wire:&[u8],expected:&Value)->Result<Value>{
    if wire.is_empty()||wire.len()>1048576||wire.iter().any(|b|!(0x20..=0x7e).contains(b)){
        return Err("census wire encoding or budget".into());
    }
    let v:Value=serde_json::from_slice(wire).map_err(crate::err)?;
    object(&v,ROOT)?; object(expected,PIN)?;object(&v["pin"],PIN)?;
    if &v["pin"]!=expected{return Err("census snapshot mismatch".into());}
    if text(expected,"producer")?!="RUST_CHECKED_CENSUS_V1"
        ||!hex(text(expected,"compiler")?,40)
        ||["source","guest","graph"].iter().any(|k|!text(expected,k).is_ok_and(|s|hex(s,64)))
        ||!matches!(text(expected,"profile")?,"STRICT"|"COMPATIBILITY"){
        return Err("invalid census pin".into());
    }
    let generation=text(expected,"generation")?;
    let n=generation.parse::<i64>().map_err(crate::err)?;
    if n<0||n.to_string()!=generation{return Err("invalid census generation".into());}
    let unit=text(expected,"unit")?;
    if unit.len()>512||unit.is_empty()||!unit.split('/').all(|p|!p.is_empty()&&p!="."&&p!=".."&&p.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.-".contains(&b))){
        return Err("invalid census unit".into());
    }
    number(&expected["function_index"],u32::MAX as u64)?;
    let nodes=array(&v["nodes"],256)?;
    if nodes.is_empty(){return Err("empty census graph".into());}
    let mut indegree=vec![0usize;nodes.len()];let mut edges=0usize;let mut graph=Vec::new();
    for node in nodes{
        object(node,NODE)?;let kind=text(node,"kind")?;
        let targets=array(&node["targets"],1024)?;
        edges+=targets.len();if edges>1024{return Err("census edge budget".into());}
        match kind{
            "RETURN"|"PROPAGATE"|"GAP" if targets.is_empty()=>{},
            "STEP"|"THROW"|"RAISE" if !targets.is_empty()=>{},
            _=>return Err("invalid census graph node".into())
        }
        let mut row=Vec::new();
        for target in targets{
            let t=number(target,(nodes.len()-1) as u64)? as usize;
            if row.last().is_some_and(|p|*p>=t){return Err("unordered census targets".into());}
            row.push(t);indegree[t]+=1;
        }
        graph.push(row);
    }
    let mut seen=vec![false;nodes.len()];seen[0]=true;
    let mut queue=VecDeque::from([0usize]);
    while let Some(i)=queue.pop_front(){for &j in &graph[i]{if !seen[j]{seen[j]=true;queue.push_back(j);}}}
    if seen.iter().any(|x|!*x){return Err("unreachable census node".into());}
    let mut queue:VecDeque<usize>=indegree.iter().enumerate().filter_map(|(i,n)|(*n==0).then_some(i)).collect();
    let mut visited=0;
    while let Some(i)=queue.pop_front(){visited+=1;for &j in &graph[i]{indegree[j]-=1;if indegree[j]==0{queue.push_back(j);}}}
    if visited!=nodes.len(){return Err("cyclic census graph".into());}
    let catches=array(&v["catches"],4096)?;let events=array(&v["events"],4096)?;
    if catches.len()+events.len()>4096{return Err("census ordinal budget".into());}
    let opaque=number(&v["opaque_regions"],4096)?;
    let mut catch_ids=BTreeSet::new();let mut slots=BTreeMap::<u64,u64>::new();let mut previous=None;
    for c in catches{
        object(c,CATCH)?;
        let id=number(&c["ordinal"],4095)?;
        let saved=number(&c["saved_slot"],u32::MAX as u64)?;
        let snapshot=number(&c["snapshot_slot"],u32::MAX as u64)?;
        if previous.is_some_and(|p|p>=id)||saved==snapshot||optional(&c["outer_catch"],4095)?.is_some_and(|p|!catch_ids.contains(&p)){
            return Err("invalid census catch".into());
        }
        previous=Some(id);catch_ids.insert(id);slots.entry(snapshot).or_insert(id);
    }
    previous=None;let mut result=Vec::new();
    for e in events{
        object(e,EVENT)?;let id=number(&e["ordinal"],4095)?;
        let kind=text(e,"kind")?;let operand=text(e,"operand")?;
        let candidate=optional(&e["catch_candidate"],4095)?;
        let slot=optional(&e["handle_slot"],u32::MAX as u64)?;
        if previous.is_some_and(|p|p>=id)||catch_ids.contains(&id)||!matches!(kind,"THROW"|"RAISE")
            ||candidate.is_some_and(|p|kind!="THROW"||p>=id||!catch_ids.contains(&p)){
            return Err("invalid census event or route".into());
        }
        match (operand,slot){
            ("FRESH_BUILTIN_ERROR",None)=>{},
            ("LOCAL_BUILTIN_ERROR",Some(_)) if kind=="THROW"=>{},
            ("CAUGHT_BUILTIN_ERROR",Some(s)) if kind=="THROW"&&slots.get(&s).is_some_and(|p|*p<id)=>{},
            _=>return Err("invalid census operand".into())
        }
        previous=Some(id);
        result.push(json!({"ordinal":id,"kind":kind,"catch_candidate":candidate,"operand":operand,
            "handle_slot":slot,"nominal_match":"UNKNOWN","activation":"UNKNOWN","site_key":null,"occurrence_id":null}));
    }
    if canonical(&v).as_bytes()!=wire{return Err("noncanonical census wire".into());}
    Ok(json!({"namespace":"CHECKED_IR_ORDINAL","pin":expected,"events":result,
        "opaque_regions":opaque,"complete":false,"proof_available":false,"unknown_remainder":true}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn canonical_wire_and_identity_boundaries(){
        let pin=json!({"producer":"RUST_CHECKED_CENSUS_V1","compiler":"a".repeat(40),"source":"b".repeat(64),
            "guest":"c".repeat(64),"graph":"d".repeat(64),"generation":"7","unit":"src/main.atto",
            "profile":"STRICT","function_index":0});
        let v=json!({"pin":pin,"nodes":[{"kind":"RETURN","targets":[]}],
            "catches":[{"ordinal":1,"saved_slot":0,"snapshot_slot":1,"outer_catch":null}],
            "events":[{"ordinal":2,"kind":"THROW","catch_candidate":1,"operand":"FRESH_BUILTIN_ERROR","handle_slot":null}],
            "opaque_regions":1});
        let wire=canonical(&v);
        let r=decode(wire.as_bytes(),&v["pin"]).unwrap();
        assert_eq!(r["events"][0]["site_key"],Value::Null);
        assert_eq!(r["events"][0]["occurrence_id"],Value::Null);
        assert_eq!(r["proof_available"],false);
        for bad in [wire.replace("\"generation\":\"7\"","\"generation\":\"7\",\"generation\":\"7\""),
            wire.replace("\"ordinal\":2","\"ordinal\":2e0"),format!(" {wire}"),format!("{wire}\n"),
            wire.replace("\"kind\":\"RETURN\"","\"kind\":\"RETURN\",\"kind\":\"RETURN\"")]{
            assert_ne!(bad,wire);assert!(decode(bad.as_bytes(),&v["pin"]).is_err());
        }
        for field in ["compiler","source","guest","graph","generation","unit","profile","function_index"]{
            let mut pin=v["pin"].clone();pin[field]=Value::Null;
            assert!(decode(wire.as_bytes(),&pin).is_err());
        }
    }
    #[test]
    fn graph_oracle_all_four_node_edges(){
        let pin=json!({"producer":"RUST_CHECKED_CENSUS_V1","compiler":"a".repeat(40),"source":"b".repeat(64),
            "guest":"c".repeat(64),"graph":"d".repeat(64),"generation":"7","unit":"main.atto","profile":"STRICT","function_index":0});
        let mut admitted=0;
        for mask in 0..4096u32{
            let mut reach=[[false;4];4];let mut bit=0;let mut nodes=Vec::new();
            for i in 0..4{
                let mut targets=Vec::new();
                for j in 0..4{if i!=j{if mask&(1<<bit)!=0{reach[i][j]=true;targets.push(j);}bit+=1;}}
                nodes.push(json!({"kind":if targets.is_empty(){"GAP"}else{"STEP"},"targets":targets}));
            }
            for k in 0..4{for i in 0..4{for j in 0..4{let via=reach[i][k]&&reach[k][j];reach[i][j]|=via;}}}
            let want=(0..4).all(|i|!reach[i][i])&&(1..4).all(|i|reach[0][i]);
            let v=json!({"pin":pin,"nodes":nodes,"catches":[],"events":[],"opaque_regions":0});
            let actual=decode(canonical(&v).as_bytes(),&v["pin"]).is_ok();assert_eq!(actual,want,"mask {mask}");
            admitted+=usize::from(actual);
        }
        assert_eq!(admitted,79);
    }
}
