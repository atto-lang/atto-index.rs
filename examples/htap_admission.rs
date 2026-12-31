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
    let recovery: usize = match std::env::args().nth(1) {
        None => 2,
        Some(arg) => arg.parse().expect("expected post-pin window count"),
    };
    assert!((1..=256).contains(&recovery));
    let windows = recovery + 2;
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
        let mut decisions = Vec::new();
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
            let s = status();
            limits.push(s.effective_limit);
            if s.adaptive {
                assert_eq!(s.completed_windows as usize, limits.len());
                decisions.push((
                    s.commit_p95.unwrap().as_nanos(),
                    s.pending_frames,
                    s.last_queue_wait_max.as_millis(),
                    s.recovered_on_drain,
                ));
            }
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
        for _ in 0..recovery {
            phase(&mut w);
        }
        let elapsed = start.elapsed();
        assert_eq!(w.generation().unwrap(), 32 * windows as i64);
        assert_eq!(reads.len(), 64 * windows);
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
            if status().adaptive { windows as u64 } else { 0 }
        );
        assert_eq!(
            &limits[..2],
            if status().adaptive { &[2, 1] } else { &[4, 4] }
        );
        // Independently replay the public measurements outside the timed region.
        let (mut expected, mut healthy) = (4usize, 0);
        for (i, &(ns, frames, wait_ms, recovered)) in decisions.iter().enumerate() {
            let accelerate = status().drain_enabled
                && expected < 4
                && wait_ms >= 50
                && ns <= 2_000_000
                && i > 0
                && decisions[i - 1].0 <= 2_000_000
                && matches!((decisions[i-1].1,frames),(Some(old),Some(now)) if old<1024 && now<=512 && now<old);
            assert_eq!(recovered, accelerate);
            if accelerate {
                expected += 1;
                healthy = 0;
            } else {
                match frames {
                    Some(0) if ns <= 2_000_000 => {
                        healthy += 1;
                        if healthy == 3 {
                            expected = (expected + 1).min(4);
                            healthy = 0;
                        }
                    }
                    Some(0..=1023) if ns < 5_000_000 => healthy = 0,
                    _ => {
                        expected = (expected / 2).max(1);
                        healthy = 0;
                    }
                }
            }
            assert_eq!(
                limits[i],
                expected,
                "admission decision in window {}",
                i + 1
            );
            println!(
                "window={} commit_p95_ns={ns} pending={frames:?} cap={} queue_max_ms={wait_ms} drain_growth={recovered}",
                i + 1,
                limits[i]
            );
        }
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
