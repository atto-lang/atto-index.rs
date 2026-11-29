use atto_index::{Delta, Direction, Index, Manifest, Result};
use std::{env, fs, path::Path};
fn run() -> Result<()> {
    let a: Vec<String> = env::args().collect();
    let p = |i:usize| -> Result<&str> { a.get(i).map(String::as_str).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput,"missing argument").into()) };
    let command = p(1)?;
    let path = Path::new(p(2)?);
    match (command,a.len()) {
        ("compare-pilots",4) => {
            use std::io::Read;
            fn read_unit(path:&Path)->Result<atto_index::Unit>{
                let mut bytes=Vec::new();
                fs::File::open(path)?.take(16*1024*1024+1).read_to_end(&mut bytes)?;
                if bytes.len()>16*1024*1024 {return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,"pilot input too large").into());}
                Ok(serde_json::from_slice(&bytes)?)
            }
            let comparison=atto_index::pilot_compare::compare(&read_unit(path)?,&read_unit(Path::new(p(3)?))?)?;
            println!("{}",serde_json::to_string(&comparison)?);
            if !comparison.matches{return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,"pilot projection mismatch").into());}
        }
        ("init",4) => println!("{}",serde_json::to_string(&Index::initialize(path,p(3)?)?.status()?)?),
        ("mcp",3) => atto_index::mcp::serve(&mut Index::open(path,false)?)?,
        ("mcp",4) => {
            let mut index=Index::open(path,false)?;
            index.open_runtime(Path::new(p(3)?))?;
            atto_index::mcp::serve(&mut index)?;
        }
        ("coverage-manifest",3) => println!("{}",Index::open(path,false)?.coverage_manifest()?),
        ("coverage-gaps",7) => {
            let mut index=Index::open(path,false)?;
            index.open_runtime(Path::new(p(3)?))?;
            println!("{}", index.coverage_gaps(p(4)?,p(5)?.parse()?,p(6)?.parse()?)?);
        }
        ("related",7) | ("reverse-related",7) => println!("{}",serde_json::to_string(
            &Index::open(path,false)?.related(p(3)?,p(4)?,p(5)?.parse()?,p(6)?.parse()?,command=="reverse-related")?)?),
        ("status",3) => println!("{}",serde_json::to_string(&Index::open(path,false)?.status()?)?),
        ("freshness",4) => {
            let manifest: Manifest = serde_json::from_slice(&fs::read(p(3)?)?)?;
            println!("{}",serde_json::to_string(&Index::open(path,false)?.freshness(&manifest)?)?);
        }
        ("apply",4) => {
            let delta: Delta = serde_json::from_slice(&fs::read(p(3)?)?)?;
            let generation = Index::open(path,true)?.apply(&delta)?;
            println!("{}",serde_json::json!({"generation":generation}));
        }
        ("affected",n) if n>=5 => println!("{}",serde_json::to_string(
            &Index::open(path,false)?.affected(&a[4..],p(3)?.parse()?)?)?),
        ("slice",n) if n>=9 => {
            let direction = match p(4)? {
                "forward" => Direction::Forward, "backward" => Direction::Backward,
                "both" => Direction::Both,
                _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"unknown direction").into()),
            };
            println!("{}",serde_json::to_string(&Index::open(path,false)?.graph_slice(
                p(3)?,&a[8..],direction,p(5)?.parse()?,p(6)?.parse()?,p(7)?.parse()?)?)?);
        }
        ("find",5) => println!("{}",serde_json::to_string(&Index::open(path,false)?.find_snapshot(p(3)?,p(4)?.parse()?)?)?),
        ("paths",8) | ("reverse-paths",8) => println!("{}",serde_json::to_string(
            &Index::open(path,false)?.paths(p(3)?,p(4)?,p(5)?,p(6)?.parse()?,p(7)?.parse()?,command=="reverse-paths")?)?),
        _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,
            "usage: atto index compare-pilots LEFT.json RIGHT.json | mcp STATIC_DB [RUNTIME_DB] | coverage-manifest STATIC_DB | coverage-gaps STATIC_DB RUNTIME_DB MAP_ID AFTER LIMIT | related/reverse-related DB ROOT KIND DEPTH LIMIT | init DB CONFIG | status DB | freshness DB MANIFEST | apply DB DELTA | affected DB LIMIT ROOT... | slice DB ROOT DIRECTION DEPTH NODES EDGES KIND... | find DB NAME LIMIT | paths/reverse-paths DB FROM TO KIND DEPTH BUDGET").into()),
    }
    Ok(())
}
fn main() { if let Err(e)=run() { eprintln!("atto-index: {e}"); std::process::exit(1); } }
