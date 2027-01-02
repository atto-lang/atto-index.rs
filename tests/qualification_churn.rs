//! Replayable state-machine checks on small package/namespace graphs.
#[allow(dead_code)]
mod qualification_context;
use qualification_context::{prepared,SCENARIOS};
use atto_index::{coverage,ingest,mcp,store::Store};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};

// Action, path, destination, actor, package, namespace.
type Op = [usize;6];
type Unit = (usize,usize,usize);
fn path(id:usize)->String { format!("src/u{id}.atto") }
fn materialize(id:usize, (a,p,n):Unit)->ingest::PreparedUnit {
    let (actor,code)=SCENARIOS[a];
    prepared(&path(id),actor,code,p,n)
}
fn view(s:&Store, tool:&str, args:Value, part:&str)->Result<Value,String> {
    let value=mcp::call_tool(s,None,&format!("atto_index_{tool}"),&args)?;
    value.get(part).cloned().ok_or_else(||format!("missing {part}"))
}

// Track semantic transitions, independent of Rust code coverage.
type Feature=(usize,usize,bool,bool,bool,usize);
fn replay(ops:&[Op])->Result<BTreeSet<Feature>,String> {
    let mut seen=BTreeSet::new();
    let mut db=Store::open_memory()?;
    let mut state=BTreeMap::<usize,Unit>::new();
    for &[op,id,dest,a,p,n] in ops {
        let prior=state.clone();
        let mut changed=vec![];
        let mut removed=vec![];
        let mut set=|k,value| changed.push((k,value));
        match op {
            0 => if state.remove(&id).is_some() { removed.push(path(id)); },
            1 if id==dest => {},
            1 => if let Some(unit)=state.remove(&id) {
                removed.push(path(id));
                set(dest,unit);
            },
            2 => set(id,(state.get(&id).map_or(a,|v|v.0),p,n)),
            _ => set(id,(a,p,n)),
        }
        let rows=changed.into_iter().map(|(k,value)|{
            state.insert(k,value);
            materialize(k,value)
        }).collect::<Vec<_>>();
        let before=db.generation()?;
        ingest::apply_refresh(&mut db,before,&rows,&removed)?;
        let advanced=db.generation()?;
        if advanced!=before+i64::from(prior!=state) {return Err("unexpected publication generation".into());}
        seen.insert((op,prior.len(),prior.contains_key(&id),prior.contains_key(&dest),advanced>before,state.len()));
        let mut clean=Store::open_memory()?;
        let units=state.iter().map(|(&k,&v)| materialize(k,v)).collect::<Vec<_>>();
        let base=clean.generation()?;
        ingest::apply_refresh(&mut clean,base,&units,&[])?;
        if state.is_empty() {
            for store in [&db,&clean] {
                if store.conn.query_row("SELECT count(*) FROM units",[],|r|r.get::<_,usize>(0))
                    .map_err(|e|e.to_string())?!=0 || coverage::manifest_report(store).is_ok() {
                    return Err("empty workspace drift".into());
                }
            }
        } else if coverage::manifest_report(&db)?!=coverage::manifest_report(&clean)? {
            return Err("manifest drift".into());
        }
        let compare=|tool:&str,args:Value,key:&str|->Result<Value,String>{
            let v=view(&db,tool,args.clone(),key)?;
            if v!=view(&clean,tool,args,key)? { return Err(format!("{tool} {key} drift")); }
            Ok(v)
        };
        let shared=compare("diagnostics",json!({"code":"E_SHARED"}),"items")?;
        if shared.as_array().map(Vec::len)!=Some(state.len()) {return Err("shared cardinality".into());}
        for package in 0..3 {
            for ns in 0..2 {
                let got=compare("diagnostics",json!({"code":"E_SHARED",
                    "package":format!("org.test.p{package}@1"),"namespace":format!("ns{ns}")}),"items")?;
                let expected:Vec<_>=state.iter().filter(|(_,v)|v.1==package&&v.2==ns)
                    .map(|(&k,v)|json!([path(k),SCENARIOS[v.0].0])).collect();
                let actual:Vec<_>=got.as_array().ok_or("items")?.iter().map(|v|json!([v["unit"],v["actor"]])).collect();
                if actual!=expected { return Err("scoped reverse diagnostic".into()); }
            }
        }
        for (&k,&(actor,_,_)) in &state {
            let file=path(k);
            let sites=compare("diagnostics",json!({"unit":file,"line":4}),"items")?;
            if sites[0]["code"]!=SCENARIOS[actor].1 || sites[1]["code"]!="E_SHARED" {return Err("forward diagnostic".into());}
            compare("callers",json!({"target":format!("{file}::receive")}),"edges")?;
            compare("related",json!({"target":format!("{file}::copy"),"direction":"up"}),"related")?;
            compare("references",json!({"target":format!("{file}::pending")}),"references")?;
        }
    }
    Ok(seen)
}

// Bound replay cost. A reduced trace preserves the original error class.
fn shrink<T:Clone>(mut trace:Vec<T>,mut fails:impl FnMut(&[T])->bool)->Vec<T> {
    let mut width=trace.len()/2;
    let mut trials=0;
    while width>0 && trials<128 {
        let mut pos=0;
        while pos+width<=trace.len() && trials<128 {
            let mut next=trace.clone();
            next.drain(pos..pos+width);
            trials+=1;
            if fails(&next) {trace=next;} else {pos+=width;}
        }
        width/=2;
    }
    trace
}

#[test]
fn reduction_keeps_required_subsequence() {
    assert_eq!(shrink(vec![0,1,2,3,4,5],|x|x.contains(&1)&&x.contains(&4)),vec![1,4]);
}

#[test]
fn permanent_traces() {
    let cases:Vec<Vec<Op>>=serde_json::from_str(include_str!("../qualification/corpus/scopes.json")).unwrap();
    for ops in cases { replay(&ops).unwrap(); }
}
#[test]
#[ignore="opt in to longer seeded qualification"]
fn generated_edits() {
    let seed=std::env::var("ATTO_SEED").unwrap_or_else(|_|"20270102".into()).parse::<u64>().unwrap();
    let mut rng=seed;
    let mut pick=|max:u64| {
        rng=rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((rng>>24)%max) as usize
    };
    let rounds=if std::env::var("ATTO_SCALE").as_deref()==Ok("large"){512}else{32};
    for block in 0..rounds/32 {
        let ops:Vec<Op>=(0..32).map(|_|[pick(5),pick(6),pick(6),pick(10),pick(3),pick(2)]).collect();
        if let Err(reason)=replay(&ops){
            let minimal=shrink(ops,|x|replay(x).as_ref().err()==Some(&reason));
            panic!("seed {seed} block {block} {reason} replay {}",json!(minimal));
        }
    }
    println!("ATTO_CHURN {}",json!({"edits":rounds,"seed":seed,"rebuilds":rounds}));
}

#[test]
#[ignore="semantic coverage-guided edit sequences"]
fn mutate_corpus() {
    let mut seed=std::env::var("ATTO_SEED").unwrap_or_else(|_|"20270102".into()).parse::<u64>().unwrap();
    let initial=seed;
    let mut pick=|limit:usize| {
        seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed>>32) as usize % limit
    };
    let mut corpus:Vec<Vec<Op>>=serde_json::from_str(include_str!("../qualification/corpus/scopes.json")).unwrap();
    let mut covered=BTreeSet::new();
    for ops in &corpus { covered.extend(replay(ops).unwrap()); }
    let rounds=if std::env::var("ATTO_SCALE").as_deref()==Ok("large"){128}else{8};
    let mut edits=0;
    for trial in 0..rounds {
        let mut trace=corpus[pick(corpus.len())].clone();
        for _ in 0..=pick(3) {
            let pos=pick(trace.len());
            let fresh=[pick(5),pick(6),pick(6),pick(10),pick(3),pick(2)];
            match pick(5) {
                0 if trace.len()>1 => {trace.remove(pos);},
                1 if trace.len()<16 => trace.insert(pos,fresh),
                2 => {let other=pick(trace.len());trace.swap(pos,other);},
                3 => {let field=pick(6);trace[pos][field]=fresh[field];},
                _ => trace[pos]=fresh,
            }
        }
        edits+=trace.len();
        match replay(&trace) {
            Ok(features)=>{
                let count=covered.len();
                covered.extend(features);
                if covered.len()>count {corpus.push(trace);}
            }
            Err(reason)=>{
                let reduced=shrink(trace,|x|replay(x).as_ref().err()==Some(&reason));
                panic!("seed {initial} mutation {trial} {reason} replay {}",json!(reduced));
            }
        }
    }
    println!("ATTO_MUTATIONS {}",json!({"trials":rounds,"edits":edits,"transitions":covered.len(),"corpus":corpus.len()}));
}
