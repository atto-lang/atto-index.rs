//! Seeded stateful differential tests of the real publication API.
use atto_index::{diagnostics, facts, ingest, mcp, store::Store, update::hex_sha256};
use serde_json::{json,Value};
use std::collections::BTreeMap;

fn prepared(path: &str, code: &str) -> ingest::PreparedUnit {
    let source = format!("// {code}\n");
    let header = json!({"kind":"unit","schema":facts::SCHEMA,"unit":path,
        "source_sha256":hex_sha256(source.as_bytes()),"compiler":"atto-source.rs",
        "compiler_version":"test","outcome":"accepted","lines":1});
    let function = json!({"kind":"function","id":"fn:f","qname":"f","line":1,"end_line":1,
        "col":1,"coverage":"full","gaps":[],"ret":"void","suspends":false,
        "diagnostic_index_v1":{"fingerprints":{},"sites":[
            {"line":1,"col":1,"code":code,"relation":"emits"},
            {"line":1,"col":2,"code":"E_SHARED","relation":"handles"}]}});
    let unit = facts::parse(&format!("{header}\n{function}\n")).unwrap();
    ingest::PreparedUnit { unit, size:source.len() as i64, source, mtime_ns:1 }
}

fn view(s:&Store, args:Value) -> Value {
    mcp::call_tool(s,None,diagnostics::TOOL,&args).unwrap()["items"].clone()
}

#[test]
#[ignore = "runs in the scheduled verification workflow"]
fn publication_matches_rebuild() {
    let mut seed = std::env::var("ATTO_SEED").unwrap().parse::<u64>().unwrap();
    let rounds = if std::env::var("ATTO_SCALE").as_deref()==Ok("large") {4096} else {128};
    let mut live = Store::open_memory().unwrap();
    let mut expected = BTreeMap::<String,String>::new();
    let mut g = live.generation().unwrap();
    let mut events = [0usize;5];
    for i in 0..rounds {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let path = format!("u{}.atto",(seed>>20)%16);
        let code = format!("E_{}",(seed>>32)%8);
        let op = ((seed>>48)%5) as usize;
        events[op]+=1;
        let previous = expected.get(&path).cloned();
        let mut new = Vec::new();
        let mut deleted = Vec::new();
        let mut base = g;
        let mut valid = true;
        match op {
            0 => { new.push(prepared(&path,&code)); expected.insert(path.clone(),code); }
            1 => { deleted.push(path.clone()); valid=expected.remove(&path).is_some(); }
            2 => { new.push(prepared(&path,&code)); base=g-1; valid=false; }
            3 => {
                new.push(prepared(&path,&code));
                let mut bad = prepared("invalid.atto","E_BAD");
                bad.unit.records[0]["diagnostic_index_v1"]["sites"][0]["line"]=json!(2);
                new.push(bad);
                valid=false;
            }
            _ => if let Some(old) = &previous { new.push(prepared(&path,old)); },
        }
        let result=ingest::apply_refresh(&mut live,base,&new,&deleted);
        assert_eq!(result.is_ok(),valid,"step {i} op {op} {result:?}");
        if valid && previous.as_ref()!=expected.get(&path) {g+=1;}
        assert_eq!(live.generation().unwrap(),g,"step {i}");
        let page=view(&live,json!({"unit":path,"line":1}));
        if let Some(current)=expected.get(&path) {
            assert_eq!(page.as_array().unwrap().len(),2);
            assert_eq!(page[0]["code"],current.as_str());
        } else {
            assert_eq!(page,json!([]));
        }
        if i%64==0 || i+1==rounds {
            let mut clean=Store::open_memory().unwrap();
            let batch:Vec<_>=expected.iter().map(|(file,c)|prepared(file,c)).collect();
            let start=clean.generation().unwrap();
            ingest::apply_refresh(&mut clean,start,&batch,&[]).unwrap();
            for code in (0..8).map(|n| format!("E_{n}")).chain(["E_SHARED".into(),"E_BAD".into()]) {
                let args=json!({"code":code});
                assert_eq!(view(&live,args.clone()),view(&clean,args),"step {i} code {code}");
            }
        }
    }
    assert!(events.iter().all(|n|*n>0));
    println!("ATTO_PUBLICATION {}",json!({"rounds":rounds,"events":events,"generation":g}));
}
