//! Narrow cross-backend projection for the closed scalar emitter pilots.
//! Full source/typed graph parity requires a later canonical schema.
use crate::{Unit,Result,invalid};
use std::collections::{BTreeMap,BTreeSet};
use serde::Serialize;
type Fact=Vec<String>;
#[derive(Debug,Serialize)]
pub struct Comparison{
    pub matches:bool,
    pub left_only:Vec<Fact>,
    pub right_only:Vec<Fact>,
    pub common_count:usize,
    pub semantics:&'static str,
}
fn project(unit:&Unit)->Result<BTreeSet<Fact>>{
    if unit.id.is_empty()||unit.fingerprint.is_empty()||!unit.dependencies.is_empty()||
        unit.nodes.len()+unit.edges.len()>30000 {
        return Err(invalid("unsupported scalar-pilot unit profile"));
    }
    let mut nodes=BTreeMap::new();
    let mut out=BTreeSet::new();
    let mut functions=0;
    for n in &unit.nodes{
        if n.id.is_empty()||n.evidence.is_empty()||nodes.insert(n.id.as_str(),n.kind.as_str()).is_some(){
            return Err(invalid("empty or duplicate node identity/evidence"));
        }
        if matches!(n.kind.as_str(),"function"|"parameter"|"return"){
            if n.kind=="function"{functions+=1;}
            out.insert(vec!["node".into(),n.id.clone(),n.kind.clone(),n.name.clone()]);
        }
    }
    if functions==0{return Err(invalid("empty callable projection"));}
    for e in &unit.edges{
        if !nodes.contains_key(e.source.as_str())||!nodes.contains_key(e.target.as_str())||e.evidence.is_empty(){
            return Err(invalid("dangling edge or missing evidence"));
        }
        if e.kind=="CALLS"{
            if nodes.get(e.source.as_str())!=Some(&"function")||
                nodes.get(e.target.as_str())!=Some(&"function")||e.certainty!="MAY" {
                return Err(invalid("unsupported pilot call edge"));
            }
            out.insert(vec!["edge".into(),e.kind.clone(),e.source.clone(),e.target.clone(),e.certainty.clone()]);
        }
    }
    Ok(out)
}
pub fn compare(left:&Unit,right:&Unit)->Result<Comparison>{
    if left.id!=right.id{return Err(invalid("unit identity mismatch"));}
    let a=project(left)?;let b=project(right)?;
    Ok(Comparison{matches:a==b,left_only:a.difference(&b).cloned().collect(),
        right_only:b.difference(&a).cloned().collect(),common_count:a.intersection(&b).count(),
        semantics:"scalar_pilot_declarations_and_call_adjacency_only_not_full_fact_or_execution_parity"})
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Node,Edge};
    fn sample()->Unit{
        Unit{id:"unit:fixture".into(),fingerprint:"v1".into(),dependencies:vec![],
        nodes:vec![Node{id:"f".into(),kind:"function".into(),name:"f".into(),evidence:"a".into()},
            Node{id:"g".into(),kind:"function".into(),name:"g".into(),evidence:"b".into()}],
        edges:vec![Edge{source:"f".into(),target:"g".into(),kind:"CALLS".into(),certainty:"MAY".into(),evidence:"site".into()}]}
    }
    #[test]fn order_and_backend_fingerprint_do_not_affect_projection(){
        let a=sample();let mut b=sample();b.fingerprint="backend2".into();b.nodes.reverse();
        assert!(compare(&a,&b).unwrap().matches);
        b.edges.clear();let d=compare(&a,&b).unwrap();assert!(!d.matches);assert_eq!(d.left_only.len(),1);
    }
    #[test]fn rejects_empty_dangling_or_strengthened_facts(){
        let a=sample();let mut b=sample();b.edges[0].certainty="EXACT".into();
        assert!(compare(&a,&b).is_err());
        b.edges[0].certainty="MAY".into();b.edges[0].target="missing".into();
        assert!(compare(&a,&b).is_err());
        b.nodes.clear();assert!(compare(&a,&b).is_err());
    }
}
