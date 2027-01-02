//! Real debugger reader and probe map writer over a synthetic v5 recording.
#[allow(dead_code)]
mod qualification_context;
use atto_index::{dependency_store::{site_membership,site_pins},store::Store,update::hex_sha256,mcp};
use serde_json::json;
use std::{path::PathBuf,fs,process::{Command,Stdio},io::Write};

struct Scratch(PathBuf);
impl Drop for Scratch {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}

#[test]
#[ignore="requires the matching offline debugger"]
fn actor_transition_to_incident() {
    let mut db=Store::open_memory().unwrap();
    let map=qualification_context::workspace(&mut db);
    let file="Payments.atto";
    let pins=site_pins(&db,&[file]).unwrap();
    let source=pins["units"][file]["source_sha256"].as_str().unwrap();
    let key=pins["units"][file]["sites"][0].as_str().unwrap();
    let image=hex_sha256(b"fixture-image");
    let object=hex_sha256(b"fixture-object");
    let list=hex_sha256(format!("atto-actor-sites-v1\n{source}\n{key}\t4\t1\n").as_bytes());
    let dir=std::env::temp_dir().join(format!("atto-actor-probes-{}",std::process::id()));
    fs::create_dir(&dir).unwrap();
    let dir=Scratch(dir);
    fs::write(dir.0.join("pins.json"),pins.to_string()).unwrap();
    fs::write(dir.0.join("receipt.json"),json!({"binary_sha256":image,"compiled_source_object_sha256":object}).to_string()).unwrap();
    fs::write(dir.0.join("map.json"),json!({"build":{"source_tree":format!("sha256:{source}"),"artifact_sha256":object},
        "sites":[{"semantic_id":key,"file":file,"line":4,"column":1}]}).to_string()).unwrap();
    let recording=format!("atto-actor-events-v5\nimage\t1\t{image}\t{list}\n\
        actor\t0\tmain\t2\t0\nactor\t1\tPayments\t3\t0\n\
        event\t0\t0\t1\t1\tspawn\t1\t-\t-\t-\t-\n\
        event\t1\t0\t1\t1\tsend\t1\t1\t-\t-\t-\n\
        event\t2\t1\t1\t1\treceive\t-\t1\t-\t-\t-\n\
        event\t3\t1\t1\t1\tpanic_notice\t-\t-\t0\tpanic\t-\n\
        event\t4\t1\t2\t1\trestart\t-\t-\t-\t-\t-\nend\t5\n");
    let mut child=Command::new(std::env::var_os("ATTO_OFFLINE").unwrap()).current_dir(&dir.0)
        .args(["actor-capture","fixture","receipt.json","map.json","pins.json","probe.tsv"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(recording.as_bytes()).unwrap();
    let out=child.wait_with_output().unwrap();
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    let events=String::from_utf8(out.stdout).unwrap();
    let probe=fs::read_to_string(dir.0.join("probe.tsv")).unwrap();
    let lines=events.lines().map(|s|s.split('\t').collect::<Vec<_>>()).collect::<Vec<_>>();
    assert_eq!(lines.len(),5);
    let event=&lines[3];
    assert_eq!(&event[7..],&["3","Payments-1","1","panic_notice","0"]);
    assert_eq!(&lines[4][7..11],&["4","Payments-1","2","restart"]);
    assert_eq!(event[6],hex_sha256(probe.as_bytes()));
    let mut rows=probe.lines();
    let header=rows.next().unwrap().split('\t').collect::<Vec<_>>();
    assert_eq!(header[1],event[3]);
    assert_eq!(header[2],event[4]);
    assert_eq!(header[3],event[5]);
    let row=rows.next().unwrap().split('\t').collect::<Vec<_>>();
    assert_eq!(row[0],event[11]);
    assert!(site_membership(&db,header[3],header[4],header[5],row[1],row[2]).unwrap());
    assert!(site_membership(&db,header[3],&"0".repeat(64),header[5],row[1],row[2]).is_err());
    // Run identity comes from this fixture explicitly. Never infer it from the site.
    let args=json!({"map_id":map,"run_id":"fail-Payments","semantic_id":format!("{}::{}",row[1],row[2])});
    let result=mcp::call_tool(&db,None,"atto_index_incident",&args).unwrap();
    assert_eq!(result["evidence"]["static_manifest_sha256"],header[3]);
    assert_eq!(result["function"]["source_sha256"],source);
    assert_eq!(result["candidate_callers"]["edges"][0]["from_key"],"Payments.atto::dispatch");
    assert_eq!(result["observed_tests"][1]["test_id"],"test-pass-Payments");
    println!("ATTO_TRACE {}",json!({"events":lines.len(),"mapped":1,"stale_rejected":true}));
}
