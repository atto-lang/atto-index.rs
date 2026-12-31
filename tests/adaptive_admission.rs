use atto_index::{facts, ingest, scan_status, store::Store};

#[test]
fn pinned_wal_reduces_admission_after_committed_writes() {
    const CHILD: &str = "ATTO_TEST_ADAPTIVE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("ATTO_INDEX_SCAN_LIMIT", "4")
            .env("ATTO_INDEX_SCAN_ADAPTIVE", "1")
            .args([
                "--exact",
                "pinned_wal_reduces_admission_after_committed_writes",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let dir = std::env::temp_dir().join(format!("atto-adapt-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("index.db");
    {
        let mut w = Store::open(&path).unwrap();
        let reader = Store::open_readonly(&path).unwrap();
        let status = || scan_status().unwrap().unwrap();
        assert!(status().adaptive);
        assert_eq!(status().effective_limit, 4);
        w.conn
            .execute_batch("PRAGMA wal_autocheckpoint=0; CREATE TABLE padding(b BLOB)")
            .unwrap();
        w.checkpoint_passive().unwrap();
        let unit = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
        reader.read_snapshot(|r|{
            let page_size:i64=w.conn.query_row("PRAGMA page_size",[],|row|row.get(0)).unwrap();
            w.conn.execute("INSERT INTO padding VALUES(zeroblob(?1))",[page_size*1100]).unwrap();
            // A rollback and a successful no-op must not consume sample slots.
            w.conn.execute_batch("CREATE TEMP TRIGGER deny BEFORE INSERT ON units BEGIN SELECT RAISE(ABORT,'fault'); END;").unwrap();
            assert!(ingest::replace_unit(&mut w,&unit,None,0,0).is_err());
            w.conn.execute_batch("DROP TRIGGER deny").unwrap();
            assert_eq!(w.remove_units(&["missing.atto".into()]).unwrap(),0);
            for i in 0..16 {
                ingest::replace_unit(&mut w,&unit,None,0,0).unwrap();
                if i==15 {assert_eq!(status().completed_windows,0);}
                assert_eq!(w.remove_units(std::slice::from_ref(&unit.path)).unwrap(),1);
            }
            let s=status();
            assert_eq!(s.completed_windows,1);
            assert!(s.pending_frames.unwrap()>=1024);
            assert_eq!(s.effective_limit,2);
            assert_eq!(w.generation()?,32);
            assert_eq!(r.generation()?,0);
            Ok(())
        }).unwrap();
        assert_eq!(w.checkpoint_passive().unwrap().pending(), Some(0));
        assert_eq!(reader.generation().unwrap(), 32);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fixed_and_misconfigured_modes_preserve_writes() {
    const MODE: &str = "ATTO_TEST_FEEDBACK_MODE";
    let Ok(mode) = std::env::var(MODE) else {
        for v in ["0", "invalid"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .env(MODE, v)
                .env("ATTO_INDEX_SCAN_LIMIT", "2")
                .env("ATTO_INDEX_SCAN_ADAPTIVE", v)
                .args(["--exact", "fixed_and_misconfigured_modes_preserve_writes"])
                .status()
                .unwrap();
            assert!(status.success());
        }
        return;
    };
    let dir = std::env::temp_dir().join(format!("atto-fixed-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    {
        let mut w = Store::open(&dir.join("db")).unwrap();
        let unit = facts::parse(include_str!("fixtures/pay.jsonl")).unwrap();
        for _ in 0..16 {
            ingest::replace_unit(&mut w, &unit, None, 0, 0).unwrap();
            assert_eq!(w.remove_units(std::slice::from_ref(&unit.path)).unwrap(), 1);
        }
        assert_eq!(w.generation().unwrap(), 32);
        let read =
            atto_index::mcp::call_tool(&w, None, "atto_index_status", &serde_json::json!({}));
        if mode == "0" {
            read.unwrap();
            let s = scan_status().unwrap().unwrap();
            assert!(!s.adaptive);
            assert_eq!(s.effective_limit, 2);
            assert_eq!(s.completed_windows, 0);
        } else {
            assert!(scan_status().is_err());
            assert!(read.unwrap_err().contains("ATTO_INDEX_SCAN_ADAPTIVE"));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
