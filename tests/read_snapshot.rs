use atto_index::store::Store;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Temp(std::path::PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "atto-snapshot-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn concurrent_commit_cannot_mix_query_generations() {
    let dir = Temp::new();
    let path = dir.0.join("index.db");
    let mut writer = Store::open(&path).unwrap();
    let reader = Store::open_readonly(&path).unwrap();
    let facts = include_str!("fixtures/pay.jsonl");
    let unit = atto_index::facts::parse(facts).unwrap();
    atto_index::ingest::replace_unit(&mut writer, &unit, None, 0, 0).unwrap();
    reader
        .read_snapshot(|s| {
            assert_eq!(s.generation()?, 1);
            writer.remove_units(std::slice::from_ref(&unit.path))?;
            assert_eq!(writer.generation()?, 2);
            assert_eq!(s.generation()?, 1);
            assert_eq!(s.unit_inventory()?.len(), 1);
            Ok(())
        })
        .unwrap();
    assert_eq!(reader.generation().unwrap(), 2);
    assert!(reader.unit_inventory().unwrap().is_empty());
    let failed: atto_index::Result<()> = reader.read_snapshot(|_| Err("test failure".into()));
    assert!(failed.is_err());
    assert!(reader.conn.is_autocommit());
    let status =
        atto_index::mcp::call_tool(&reader, None, "atto_index_status", &serde_json::json!({}))
            .unwrap();
    assert!(status.is_object());
    assert!(reader.conn.is_autocommit());
}
