//! Synthetic SQLite load with an exact count oracle for every committed generation.
use atto_index::{mcp::call_tool, store::Store};
use serde_json::json;
use std::{sync::{Arc,Barrier},thread,time::{Duration,Instant}};

#[test]
#[ignore = "explicit qualification workload"]
fn concurrent_reference_pages() {
    let large = std::env::var("ATTO_SCALE").as_deref() == Ok("large");
    let (keys, per, hot, readers, rounds, writes): (usize,usize,usize,usize,usize,usize) =
        if large { (980,1000,20000,8,1250,100) } else { (98,100,200,4,50,10) };
    let dir = std::env::temp_dir().join(format!("atto-query-load-{}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("static.sqlite");
    let mut writer = Store::open(&path).unwrap();
    let seed = Instant::now();
    writer.conn.execute_batch(&format!(
        "BEGIN IMMEDIATE;
         INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation)
         VALUES(1,'a.atto','synthetic','test','1','atto-index-facts-v1','accepted',1,0);
         INSERT INTO functions(unit_id,key,qname,arity,owner,ret,suspends,line,col,end_line,coverage,gaps)
         VALUES(1,'a.atto::f/0','f',0,'','void',0,1,1,1,'full','[]');
         WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<{keys})
         INSERT INTO bindings(unit_id,key,fn,name,type,mutable,role,line,col)
         SELECT 1,'a.atto::f/0#x@'||i,'a.atto::f/0','x'||i,'int',0,'local',1,1 FROM n;
         WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i+1<{total})
         INSERT INTO refs(unit_id,binding,fn,access,line,col)
         SELECT 1,'a.atto::f/0#x@'||(CASE WHEN i<{hot} THEN 0 ELSE 1+(i-{hot})%{keys} END),
             'a.atto::f/0','read',1,1 FROM n;
         COMMIT;",total=keys*per+hot)).unwrap();
    let seed_ms = seed.elapsed().as_millis();
    let gate = Arc::new(Barrier::new(readers+1));
    let children:Vec<_> = (0..readers).map(|id|{
        let gate = gate.clone();
        let db = Store::open_readonly(&path).unwrap();
        thread::spawn(move || {
            let mut samples = Vec::with_capacity(rounds);
            gate.wait();
            for i in 0..rounds {
                let k = if i%20==0 {0} else {1+(i*37+id*103)%keys};
                let args = json!({"target":format!("a.atto::f/0#x@{k}"),"limit":10});
                let start = Instant::now();
                let page = call_tool(&db,None,"atto_index_references",&args).unwrap();
                samples.push(start.elapsed().as_micros());
                let g:usize = page["snapshot"]["generation"].as_str().unwrap().parse().unwrap();
                assert!(g<=writes);
                assert_eq!(page["total"],if k==0 {hot+g} else {per});
                assert_eq!(page["references"].as_array().unwrap().len(),10);
                assert_eq!(page["truncated"],true);
            }
            samples
        })
    }).collect();
    let start = Instant::now();
    gate.wait();
    let mut commits = Vec::new();
    for n in 1..=writes {
        thread::sleep(Duration::from_millis(5));
        let now = Instant::now();
        let tx = writer.conn.transaction().unwrap();
        tx.execute("INSERT INTO refs(unit_id,binding,fn,access,line,col)
            VALUES(1,'a.atto::f/0#x@0','a.atto::f/0','read',1,1)",[]).unwrap();
        assert_eq!(tx.execute("UPDATE meta SET value=?1 WHERE key='generation' AND value=?2",
            [n.to_string(),(n-1).to_string()]).unwrap(),1);
        tx.commit().unwrap();
        commits.push(now.elapsed().as_micros());
    }
    let mut times:Vec<_> = children.into_iter().flat_map(|h|h.join().unwrap()).collect();
    let elapsed = start.elapsed().as_secs_f64();
    assert_eq!(times.len(),readers*rounds);
    assert_eq!(writer.generation().unwrap(),writes as i64);
    let summary = |v:&mut Vec<u128>| {
        v.sort_unstable();
        let pct = |p:usize| v[(v.len()*p).div_ceil(100)-1];
        json!({"p50":pct(50),"p95":pct(95),"p99":pct(99),"max":pct(100)})
    };
    println!("ATTO_LOAD {}",json!({"initial_refs":keys*per+hot,"readers":readers,
        "pages":times.len(),"commits":writes,"seed_ms":seed_ms,"elapsed_sec":elapsed,
        "pages_per_sec":times.len() as f64/elapsed,"query_us":summary(&mut times),
        "commit_us":summary(&mut commits)}));
    assert_eq!(writer.conn.query_row("PRAGMA quick_check",[],|r|r.get::<_,String>(0)).unwrap(),"ok");
    drop(writer);
    std::fs::remove_dir_all(dir).unwrap();
}
