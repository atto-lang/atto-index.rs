//! Opt-in fanout sweep. The generated source files exercise discovery. Synthetic
//! facts populate the regular store directly, without invoking a compiler.
use atto_index::{mcp::call_tool,store::Store,update};
use serde_json::json;
use std::{fs, path::PathBuf, sync::{Arc,Barrier}, thread, time::{Instant,Duration}};

struct Scratch(PathBuf);
impl Drop for Scratch { fn drop(&mut self) { let _=fs::remove_dir_all(&self.0); } }

fn pct(v:&mut [u128])->serde_json::Value {
    v.sort_unstable();
    let at=|p:usize| v[(v.len()*p).div_ceil(100)-1];
    json!({"p50":at(50),"p95":at(95),"p99":at(99),"max":at(100)})
}

#[test]
#[ignore="explicit multi-million-row benchmark"]
fn many_units() {
    let files:usize=match std::env::var("ATTO_FILES").as_deref(){
        Ok("100000")=>100000,Ok("10000")=>10000,Ok("100")=>100,_=>panic!("expected 100, 10000 or 100000 files")
    };
    let dir=std::env::temp_dir().join(format!("atto-index-sweep-{}",std::process::id()));
    fs::create_dir(&dir).unwrap();
    let root=Scratch(dir);
    let source="pub fnc f(): int { return 1; }\n";
    for n in 1..=files { fs::write(root.0.join(format!("{n}.atto")),source).unwrap(); }
    let start=Instant::now();
    assert_eq!(update::scan(&root.0).unwrap().len(),files);
    let scan_ms=start.elapsed().as_millis();
    let path=root.0.join("store.sqlite");
    let wal=root.0.join("store.sqlite-wal");
    let mut db=Store::open(&path).unwrap();
    let compare=std::env::var("ATTO_COMPARE").as_deref()==Ok("1");
    let fast=!compare && std::env::var("ATTO_FAST_SNAPSHOT").as_deref()==Ok("1");
    if fast { db.conn.execute_batch(include_str!("../schema/fast_snapshots_v1.sql")).unwrap(); }
    let started=Instant::now();
    // Seed by unit in small commits to keep the WAL bounded. Keep all indexes.
    let hash=update::hex_sha256(source.as_bytes());
    db.conn.execute_batch("CREATE TEMP TABLE seq(n INTEGER PRIMARY KEY);
        WITH RECURSIVE ids(n) AS(VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<1000)
        INSERT INTO seq SELECT n FROM ids;").unwrap();
    for base in (0..files).step_by(100) {
        db.conn.execute_batch(&format!(
            "BEGIN IMMEDIATE;
            INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation,source)
             SELECT n+{base},(n+{base})||'.atto','{hash}','synthetic','1','atto-index-facts-v1','accepted',1,0,'{source}'
             FROM seq WHERE n<=100;
            INSERT INTO functions(unit_id,key,qname,arity,owner,ret,suspends,line,col,end_line,coverage,gaps)
             SELECT id,path||'::f','f',0,'','int',0,1,1,1,'full','[]' FROM units WHERE id>{base};
            INSERT INTO bindings(unit_id,key,fn,name,type,mutable,role,line,col)
             SELECT id,path||'::x',path||'::f','x','int',0,'local',1,1 FROM units WHERE id>{base};
            INSERT INTO refs(unit_id,binding,fn,access,line,col)
             SELECT id,path||'::x',path||'::f','read',1,1 FROM units CROSS JOIN seq WHERE id>{base};
            COMMIT;")).unwrap();
        if base%10000==0 {println!("seeded {} units",base+100);}
    }
    db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    let seed_ms=started.elapsed().as_millis();
    let arms:&[bool]=if compare { &[false,true] } else { std::slice::from_ref(&fast) };
    for &fast in arms {
        // Only the temporary benchmark DB is restored. No clients are open here.
        if compare && fast {
            let removed=db.conn.execute(
                "DELETE FROM refs WHERE binding='1.atto::x' AND rowid>?1",[files*1000]).unwrap();
            assert_eq!(removed,if files==100 {16}else{80});
            db.conn.execute("UPDATE meta SET value='0' WHERE key='generation'",[]).unwrap();
            db.conn.execute_batch(include_str!("../schema/fast_snapshots_v1.sql")).unwrap();
            db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        }
        let db_bytes=fs::metadata(&path).unwrap().len();
        println!("ATTO_INVENTORY {}",json!({"fast_snapshot":fast,"files":files,"references":files*1000,"scan_ms":scan_ms,"seed_ms":seed_ms,"db_bytes":db_bytes}));
        let mut g=0usize;
        for readers in [16usize,32,64,128] {
            let rounds=if files==100 {4} else {20};
            let gate=Arc::new(Barrier::new(readers+1));
            let handles:Vec<_>=(0..readers).map(|id|{
                let reader=Store::open_readonly(&path).unwrap();
                let gate=gate.clone();
                thread::spawn(move ||{
                    reader.conn.execute_batch("PRAGMA cache_size=-512;").unwrap();
                    let mut times=Vec::new();
                    let mut first=Vec::new();
                    let mut previous=g;
                    gate.wait();
                    for n in 0..rounds {
                        let key=if n%2==0 {1} else {2+(id*97+n*31)%(files-1)};
                        let args=json!({"target":format!("{key}.atto::x"),"limit":10});
                        let now=Instant::now();
                        let page=call_tool(&reader,None,"atto_index_references",&args).unwrap();
                        let elapsed=now.elapsed().as_micros();
                        if n==0 {first.push(elapsed)} else {times.push(elapsed)}
                        let seen:usize=page["snapshot"]["generation"].as_str().unwrap().parse().unwrap();
                        assert!(seen>=previous && seen<=g+rounds);
                        previous=seen;
                        assert_eq!(page["total"],1000+if key==1 {seen}else{0});
                        assert_eq!(page["references"].as_array().unwrap().len(),10);
                        assert_eq!(page["snapshot"]["units"],files);
                    }
                    (first,times)
                })
            }).collect();
            let mut commits=Vec::new();
            let mut wal_max=0;
            let begin=Instant::now();
            gate.wait();
            for _ in 0..rounds {
                thread::sleep(Duration::from_millis(3));
                let t=Instant::now();
                let tx=db.conn.transaction().unwrap();
                tx.execute("INSERT INTO refs(unit_id,binding,fn,access,line,col) VALUES(1,'1.atto::x','1.atto::f','read',1,1)",[]).unwrap();
                assert_eq!(tx.execute("UPDATE meta SET value=?1 WHERE key='generation' AND value=?2",[(g+1).to_string(),g.to_string()]).unwrap(),1);
                tx.commit().unwrap();
                g+=1;
                commits.push(t.elapsed().as_micros());
                wal_max=wal_max.max(fs::metadata(&wal).unwrap().len());
            }
            let mut first=Vec::new();
            let mut warm=Vec::new();
            for h in handles { let (a,b)=h.join().unwrap(); first.extend(a);warm.extend(b); }
            let elapsed=begin.elapsed().as_secs_f64();
            let t=Instant::now();
            let busy:i64=db.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)",[],|r|r.get(0)).unwrap();
            assert_eq!(busy,0);
            let checkpoint_us=t.elapsed().as_micros();
            println!("ATTO_SWEEP {}",json!({"fast_snapshot":fast,"files":files,"readers":readers,"queries":readers*rounds,
                "per_sec":(readers*rounds) as f64/elapsed,"first_us":pct(&mut first),"later_us":pct(&mut warm),
                "commit_us":pct(&mut commits),"wal_bytes":wal_max,"checkpoint_us":checkpoint_us}));
        }
        assert_eq!(db.conn.query_row("SELECT count(*) FROM refs",[],|r|r.get::<_,usize>(0)).unwrap(),files*1000+g);
    }
}
