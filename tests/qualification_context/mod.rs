//! Synthetic compiler/runtime fixtures. All identities are deterministic.
use atto_index::{facts, ingest, store::Store, update::hex_sha256, coverage};
use serde_json::json;
pub const SCENARIOS: &[(&str,&str)] = &[
    ("Payments","E_DECLINED"),("Inventory","E_EMPTY"),("Router","E_ROUTE"),
    ("Sessions","E_EXPIRED"),("Ledger","E_REVISION"),("Replication","E_EPOCH"),
    ("Mailbox","E_PRESSURE"),("Scheduler","E_DEADLINE"),("Parser","E_TOKEN"),("Storage","E_IO"),
];
pub fn prepared(path:&str, actor:&str, code:&str, pkg:usize, ns:usize) -> ingest::PreparedUnit {
    let source=format!("// package org.test.p{pkg}@1 namespace ns{ns}\n// {actor}.dispatch\n// {actor}.receive\n// if pending then report {code}\n");
    let header=json!({"kind":"unit","schema":facts::SCHEMA,"unit":path,
        "source_sha256":hex_sha256(source.as_bytes()),"compiler":"atto-source.rs",
        "compiler_version":"fixture","outcome":"accepted","lines":4});
    let rows=[
        header,
        json!({"kind":"function","id":"dispatch","qname":format!("{actor}.dispatch"),"line":2,"end_line":2,
            "coverage":"full","gaps":[],"ret":"void","suspends":false}),
        json!({"kind":"call","fn":"dispatch","callee":"receive","call_kind":"send","certainty":"EXACT","line":2,"col":1}),
        json!({"kind":"function","id":"receive","owner":format!("actor:{actor}"),"qname":format!("{actor}.receive"),
            "line":3,"end_line":4,"coverage":"full","gaps":[],"ret":"void","suspends":true,
            "diagnostic_index_v1":{"package":format!("org.test.p{pkg}@1"),"namespace":format!("ns{ns}"),
            "fingerprints":{"ownership":hex_sha256(actor.as_bytes()),"effects":hex_sha256(b"suspends")},
            "sites":[{"line":4,"col":1,"code":code,"relation":"emits"},
                     {"line":4,"col":2,"code":"E_SHARED","relation":"may_trigger"}]}}),
        json!({"kind":"binding","fn":"receive","id":"pending","name":"pending","type":"bool","mutable":false,"role":"local","line":3}),
        json!({"kind":"binding","fn":"receive","id":"copy","name":"copy","type":"bool","mutable":false,"role":"local","line":4}),
        json!({"kind":"guard","fn":"receive","id":"g","text":"pending","form":"if","line":4,"reads":["pending"]}),
        json!({"kind":"ref","fn":"receive","binding":"pending","access":"read","line":4,"guard":"g"}),
        json!({"kind":"flow","fn":"receive","src":"pending","dst":"copy","rel":"COPIED_FROM","line":4,"guard":"g"}),
        json!({"kind":"site","fn":"receive","id":"receive/site/0","line":4,"col":1,"guard":"g"}),
    ];
    let text=rows.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
    ingest::PreparedUnit{unit:facts::parse(&text).unwrap(),size:source.len() as i64,source,mtime_ns:0}
}

pub fn workspace(s:&mut Store) -> String {
    let rows:Vec<_>=SCENARIOS.iter().enumerate().map(|(i,(actor,code))|
        prepared(&format!("{actor}.atto"),actor,code,i/2,i%2)).collect();
    let g=s.generation().unwrap();
    ingest::apply_refresh_with_identity(s,g,&rows,&[],Some("fixture-profile-v1")).unwrap();
    let digest=coverage::manifest_report(s).unwrap()["static_manifest_sha256"].as_str().unwrap().to_owned();
    let db=&s.conn;
    db.execute_batch("ATTACH ':memory:' AS runtime;
        CREATE TABLE runtime.cov_schema(singleton,version);
        INSERT INTO runtime.cov_schema VALUES(1,1);
        CREATE TABLE runtime.cov_index_maps_v1(map_id,static_manifest_sha256);
        CREATE TABLE runtime.cov_sites(map_id,ordinal,semantic_id,kind,file,line,column_no);
        CREATE TABLE runtime.cov_hits(map_id,ordinal,run_id,count);
        CREATE TABLE runtime.cov_runs(map_id,run_id,test_id,passed,complete,lost_events);
        CREATE TABLE runtime.cov_assertions(map_id,run_id,ordinal,contract_id,passed);").unwrap();
    let map=hex_sha256(b"incident fixture");
    db.execute("INSERT INTO runtime.cov_index_maps_v1 VALUES(?1,?2)",[&map,&digest]).unwrap();
    for (i,(actor,_)) in SCENARIOS.iter().enumerate() {
        let file=format!("{actor}.atto");
        let key=format!("{file}::receive/site/0");
        db.execute("INSERT INTO runtime.cov_sites VALUES(?1,?2,?3,'error',?4,4,1)",
            rusqlite::params![map,i,key,file]).unwrap();
        for (prefix,ok) in [("fail",false),("pass",true)] {
            let run=format!("{prefix}-{actor}");
            db.execute("INSERT INTO runtime.cov_runs VALUES(?1,?2,?3,?4,1,'0')",
                rusqlite::params![map,run,format!("test-{run}"),ok]).unwrap();
            db.execute("INSERT INTO runtime.cov_hits VALUES(?1,?2,?3,1)",rusqlite::params![map,i,run]).unwrap();
            db.execute("INSERT INTO runtime.cov_assertions VALUES(?1,?2,?3,'outcome',?4)",
                rusqlite::params![map,run,i,ok]).unwrap();
        }
    }
    map
}
