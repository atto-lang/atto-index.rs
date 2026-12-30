//! Mixed admission experiment. See docs/SCAN_ADMISSION.md for the paired runs.
use atto_index::{facts, ingest, scan_status, store::Store, QueryControl};
use std::{
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

fn p95(samples: &mut [Duration]) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() * 95).div_ceil(100) - 1].as_micros()
}

fn main() {
    let status = || scan_status().unwrap().expect("set ATTO_INDEX_SCAN_LIMIT=4");
    assert_eq!(status().ceiling, 4);
    let dir = std::env::temp_dir().join(format!("atto-mixed-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("db");
    {
        let mut w = Store::open(&path).unwrap();
        w.conn.execute_batch("PRAGMA wal_autocheckpoint=0; CREATE TABLE padding(b BLOB);
CREATE TABLE bench_data(v INTEGER NOT NULL);
WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<100000) INSERT INTO bench_data SELECT x FROM n").unwrap();
        assert_eq!(
            w.conn
                .query_row("PRAGMA synchronous", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            w.conn
                .query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        let pin = Store::open_readonly(&path).unwrap();
        let units = [
            include_str!("../tests/fixtures/pay.jsonl"),
            include_str!("../tests/fixtures/pay_v2.jsonl"),
        ]
        .map(|s| facts::parse(s).unwrap());
        w.checkpoint_passive().unwrap();
        let mut writes = vec![];
        let mut reads = vec![];
        let mut retries = 0usize;
        let mut limits = vec![];
        let start = Instant::now();
        let mut phase = |w: &mut Store| {
            let stores: Vec<_> = (0..8)
                .map(|_| Store::open_readonly(&path).unwrap())
                .collect();
            let barrier = &Barrier::new(9);
            thread::scope(|scope| {
                let tasks: Vec<_> = stores
                    .into_iter()
                    .map(|reader| {
                        scope.spawn(move || {
                            let mut times = vec![];
                            let mut timeouts = 0usize;
                            barrier.wait();
                            for _ in 0..8 {
                                let t = Instant::now();
                                let control = QueryControl::new(t + Duration::from_secs(5));
                                loop {
                                    match reader.read_snapshot_controlled(&control, |s| {
                                        let before = s.generation()?;
                                        let sum: i64 = s
                                            .conn
                                            .query_row("SELECT sum(v) FROM bench_data", [], |r| {
                                                r.get(0)
                                            })
                                            .unwrap();
                                        assert_eq!(sum, 5_000_050_000);
                                        assert_eq!(s.generation()?, before);
                                        Ok(())
                                    }) {
                                        Ok(()) => break,
                                        Err(e) if e == "analytical queue timeout" => timeouts += 1,
                                        Err(e) => panic!("{e}"),
                                    }
                                }
                                times.push(t.elapsed());
                            }
                            (times, timeouts)
                        })
                    })
                    .collect();
                barrier.wait();
                for i in 0..32 {
                    let t = Instant::now();
                    ingest::replace_unit(w, &units[i % 2], None, 0, 0).unwrap();
                    writes.push(t.elapsed());
                }
                for t in tasks {
                    let (samples, count) = t.join().unwrap();
                    reads.extend(samples);
                    retries += count;
                }
            });
            limits.push(status().effective_limit);
        };
        pin.read_snapshot(|p| {
            let size: i64 = w
                .conn
                .query_row("PRAGMA page_size", [], |r| r.get(0))
                .unwrap();
            w.conn
                .execute("INSERT INTO padding VALUES(zeroblob(?1))", [size * 1100])
                .unwrap();
            phase(&mut w);
            phase(&mut w);
            assert_eq!(p.generation()?, 0);
            assert!(w.checkpoint_passive()?.pending().unwrap() >= 1024);
            Ok(())
        })
        .unwrap();
        phase(&mut w);
        phase(&mut w);
        let elapsed = start.elapsed();
        assert_eq!(w.generation().unwrap(), 128);
        assert_eq!(reads.len(), 256);
        assert_eq!(w.checkpoint_passive().unwrap().pending(), Some(0));
        assert_eq!(
            w.conn
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        assert_eq!((status().active, status().waiting), (0, 0));
        assert_eq!(
            status().completed_windows,
            if status().adaptive { 4 } else { 0 }
        );
        assert_eq!(
            &limits[..2],
            if status().adaptive { &[2, 1] } else { &[4, 4] }
        );
        println!(
            "adaptive={} limits={limits:?} retries={retries} writer_p95_us={} reader_p95_us={} elapsed_ms={}",
            status().adaptive,
            p95(&mut writes),
            p95(&mut reads),
            elapsed.as_millis()
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
