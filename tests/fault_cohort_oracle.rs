use rusqlite::{params, Connection};
use std::collections::BTreeMap;

// Exercise the actual production SQL, not a copy of its cohort algorithm.
#[test]
fn cohort_matches_independent_receipt_oracle() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("ATTACH ':memory:' AS runtime;").unwrap();
    // Fixture SQL names are unqualified, so create tables in the attachment
    // by executing the schema on a separate attached file is unnecessary:
    // use the same column names and uniqueness invariants here.
    db.execute_batch("
        CREATE TABLE runtime.cov_runs(run_id TEXT PRIMARY KEY,map_id TEXT,test_id TEXT,complete INTEGER,passed INTEGER,lost_events TEXT);
        CREATE TABLE runtime.cov_hits(run_id TEXT,map_id TEXT,ordinal INTEGER,count INTEGER,PRIMARY KEY(run_id,map_id,ordinal));
        CREATE TABLE runtime.cov_sites(map_id TEXT,ordinal INTEGER,semantic_id TEXT,kind TEXT,file TEXT,line INTEGER,column_no INTEGER,PRIMARY KEY(map_id,ordinal));
        CREATE INDEX runtime.cov_runs_map ON cov_runs(map_id,complete,passed);
        CREATE INDEX runtime.cov_hits_site ON cov_hits(map_id,ordinal,run_id);
        INSERT INTO runtime.cov_sites VALUES ('A',0,'s0','region','a.atto',1,1),('A',1,'s1','region','a.atto',2,1),('B',0,'s0','region','b.atto',1,1);
        INSERT INTO runtime.cov_runs VALUES ('other','B','t0',1,0,'0');
        INSERT INTO runtime.cov_hits VALUES ('other','B',0,1);
    ").unwrap();
    let mut variants = Vec::new();
    for complete in [false, true] {
        for passed in [false, true] {
            for lost in ["0", "1"] {
                for mask in 0..5_i64 { variants.push((complete, passed, lost, mask)); }
            }
        }
    }
    let mut cases = 0;
    for duplicate in [false, true] {
        for &a in &variants {
            for &b in &variants {
                db.execute_batch("DELETE FROM runtime.cov_hits WHERE map_id='A'; DELETE FROM runtime.cov_runs WHERE map_id='A';").unwrap();
                let receipts = [("r0","t0",a),("r1",if duplicate {"t0"} else {"t1"},b)];
                let mut counts = BTreeMap::new();
                for (run,test,(complete,passed,lost,mask)) in receipts {
                    *counts.entry(test).or_insert(0) += 1;
                    db.execute("INSERT INTO runtime.cov_runs VALUES (?1,'A',?2,?3,?4,?5)",params![run,test,complete,passed,lost]).unwrap();
                    for i in 0..2_i64 {
                        if mask == 4 || mask & (1 << i) != 0 {
                            let count = if mask == 4 && i == 1 {4294967295_i64} else {1};
                            db.execute("INSERT INTO runtime.cov_hits VALUES (?1,'A',?2,?3)",params![run,i,count]).unwrap();
                        }
                    }
                }
                let mut expected = [[0_i64;4];2];
                for (_,test,(complete,passed,lost,mask)) in receipts {
                    if counts[test] != 1 || !complete || lost != "0" || mask == 4 {continue;}
                    for (i, row) in expected.iter_mut().enumerate() {
                        let offset = usize::from(passed);
                        row[2+offset] += 1;
                        if mask & (1 << i) != 0 {row[offset] += 1;}
                    }
                }
                let mut q = db.prepare(include_str!("../src/fault_localization.sql")).unwrap();
                let got = q.query_map(["A"],|r|Ok([r.get::<_,i64>(6)?,r.get(7)?,r.get(8)?,r.get(9)?])).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
                assert_eq!(got,expected.to_vec(),"{receipts:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases,3200);
}
