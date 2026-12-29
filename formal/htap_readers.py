"""Disk-backed WAL pressure with concurrent scanning readers and 500+500 commits."""
import concurrent.futures
import pathlib
import sys
import contextlib
import tempfile
import threading
import time
from htap_physical import check, connect

def run(path, readers, rounds=500, cap=None, fixed=None):
    limit = threading.Semaphore(cap) if cap else contextlib.nullcontext()
    db = connect(path)
    check(db.execute("PRAGMA journal_mode=WAL").fetchone()==("wal",), "WAL")
    db.executescript("""
        CREATE TABLE facts(v INTEGER NOT NULL);
        CREATE TABLE pin(g INTEGER NOT NULL);
        INSERT INTO pin VALUES(0);
        WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<1000)
        INSERT INTO facts SELECT b.i%2 FROM seq a CROSS JOIN seq b;
    """)
    def writes(offset):
        times = []
        for g in range(offset+1, offset+rounds+1):
            start = time.perf_counter_ns()
            db.execute("BEGIN IMMEDIATE")
            db.execute("INSERT INTO facts VALUES(?)", (g%2,))
            db.execute("UPDATE pin SET g=g+1")
            db.commit()
            times.append((time.perf_counter_ns()-start)/1e6)
        times.sort()
        return [times[(rounds*q+99)//100-1] for q in (50,95,99)]

    def verify(r,g):
        check(r.execute("SELECT g FROM pin").fetchall()==[(g,)],"generation")
        check(r.execute("SELECT max(rowid) FROM facts").fetchone()==(1000000+g,), "boundary")

    baseline = writes(0)
    barrier = threading.Barrier(readers+1, timeout=60)
    done = threading.Event()
    def scan():
        r = connect(path)
        scans = 0
        try:
            r.execute("BEGIN")
            verify(r,rounds)
            barrier.wait()
            while True:
                with limit:
                    check(r.execute("SELECT count(*),sum(v) FROM facts").fetchone()==
                      (1000000+rounds,500000+rounds//2),"scan")
                scans += 1
                if scans == fixed or (fixed is None and done.is_set()):
                    break
            check(done.wait(240), "writer timeout")
            verify(r,rounds)
            r.commit()
            r.execute("BEGIN")
            verify(r,2*rounds)
            r.commit()
            return scans
        finally:
            r.close()
    with concurrent.futures.ThreadPoolExecutor(max_workers=readers) as pool:
        jobs = [pool.submit(scan) for _ in range(readers)]
        try:
            barrier.wait()
            start = time.monotonic()
            mixed = writes(rounds)
            writer_s = time.monotonic()-start
            wal = pathlib.Path(str(path)+"-wal").stat().st_size
        finally:
            done.set()
        scans = sum(job.result() for job in jobs)
    total_s = time.monotonic()-start
    check(db.execute("PRAGMA integrity_check").fetchall()==[("ok",)], "integrity")
    db.close()
    print(dict(readers=readers, cap=cap, writer_s=writer_s, total_s=total_s, scans=scans, baseline_ms=baseline, mixed_ms=mixed, wal=wal),flush=True)

if __name__=="__main__":
    if sys.argv[2:] == ["--paired"]:
        for cap in (None, 2, 2, None):
            with tempfile.TemporaryDirectory(dir=sys.argv[1]) as d:
                run(pathlib.Path(d)/"mixed.db",64,cap=cap,fixed=4)
        sys.exit(0)
    for count in [1,4,16,64]:
        with tempfile.TemporaryDirectory(dir=sys.argv[1]) as d:
            run(pathlib.Path(d)/"mixed.db",count)
