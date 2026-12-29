"""Compact physical WAL census. Run with a disk scratch directory and partition count."""
import pathlib, sqlite3, statistics, sys, tempfile, threading, time, shutil

def check(ok, label):
    if not ok:
        raise AssertionError(label)

def connect(path):
    db = sqlite3.connect(path, isolation_level=None)
    db.execute("PRAGMA synchronous=FULL")
    check(db.execute("PRAGMA synchronous").fetchone() == (2,), "FULL")
    return db

def run(path, parts, rounds):
    start = time.monotonic()
    w = connect(path)
    check(w.execute("pragma journal_mode=wal").fetchone() == ("wal",), "wal")
    w.executescript("""
    CREATE TABLE totals(generation INTEGER, ones INTEGER);
    CREATE TEMP TABLE seed(v INTEGER);
    WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<1000)
    INSERT INTO seed SELECT i%2 FROM seq;
    """)
    rows = parts*1000000
    for p in range(parts):
        if p%50 == 0:
            print(p, path.stat().st_size, time.monotonic()-start, flush=True)
            check(shutil.disk_usage(path.parent).free > 650000000, "disk reserve")
        w.execute(f"CREATE TABLE f{p}(v INTEGER NOT NULL)")
        w.execute(f"INSERT INTO f{p} SELECT b.v FROM seed a CROSS JOIN seed b ORDER BY a.rowid,b.rowid")
    w.execute("INSERT INTO totals VALUES(0,?)", (rows//2,))
    check(w.execute("pragma wal_checkpoint(truncate)").fetchone()==(0,0,0), "checkpoint")
    def write(offset):
        ms = []
        for i in range(offset+1, offset+rounds+1):
            t = time.perf_counter_ns()
            w.execute("begin immediate")
            w.execute("INSERT INTO f0 VALUES(?)", (i%2,))
            w.execute("UPDATE totals SET generation=generation+1, ones=ones+?",(i%2,))
            w.commit()
            ms.append((time.perf_counter_ns()-t)/1e6)
        return statistics.median(ms), sorted(ms)[(95*rounds+99)//100-1]

    def verify(db, g):
        check(db.execute("SELECT * FROM totals").fetchall()==[(g,rows//2+(g+1)//2)], "totals")
        check(db.execute("SELECT max(rowid) FROM f0").fetchone()==(1000000+g,), "writer boundary")

    baseline = write(0)
    ready, done = threading.Event(), threading.Event()
    failures = []
    def reader():
        try:
            r = connect(path)
            r.execute("begin")
            verify(r,rounds)
            ready.set()
            for i in range(parts):
                n = 1000000+(rounds if i==0 else 0)
                check(r.execute(f"SELECT count(*),min(rowid),max(rowid),sum(v),sum(v!=rowid%2) FROM f{i}").fetchone()==(n,1,n,(n+1)//2,0), f"partition {i}")
            check(done.wait(180), "writer stalled")
            verify(r,rounds)
            r.commit()
            r.execute("begin")
            verify(r,2*rounds)
            check(r.execute("SELECT count(*),sum(v!=rowid%2) FROM f0 WHERE rowid>?",(1000000+rounds,)).fetchone()==(rounds,0),"delta")
            r.commit()
            r.close()
        except BaseException as exc:
            failures.append(exc)
            ready.set()
    thread = threading.Thread(target=reader)
    thread.start()
    try:
        check(ready.wait(30) and not failures, "reader startup")
        mixed = write(rounds)
        wal = pathlib.Path(str(path)+"-wal").stat().st_size
        print("writer",baseline,mixed,wal,flush=True)
    finally:
        done.set()
        thread.join()
    if failures:
        raise failures[0]
    print("census passed",time.monotonic()-start,flush=True)
    check(w.execute("pragma integrity_check").fetchall()==[("ok",)],"integrity")
    w.close()
    print(dict(sqlite=sqlite3.sqlite_version,initial=rows,final=rows+2*rounds,baseline_ms=baseline,mixed_ms=mixed,wal=wal,bytes=path.stat().st_size,seconds=time.monotonic()-start))

if __name__=="__main__":
    folder, parts, rounds = sys.argv[1:]
    check(int(parts)>0 and int(rounds)>=20,"arguments")
    with tempfile.TemporaryDirectory(dir=folder) as d:
        run(pathlib.Path(d)/"physical.db",int(parts),int(rounds))
