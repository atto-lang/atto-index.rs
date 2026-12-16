"""Reproducible synthetic WAL mixed workload; no AttoIndex qualification."""
import argparse
import pathlib
import sqlite3
import statistics
import tempfile
import threading
import time


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def connect(path):
    c = sqlite3.connect(path, isolation_level=None, timeout=5)
    c.execute('PRAGMA synchronous=FULL')
    c.execute('PRAGMA foreign_keys=ON')
    c.execute('PRAGMA wal_autocheckpoint=1000')
    return c


def run(path, rows, rounds):
    c = connect(path)
    require(c.execute('PRAGMA journal_mode=WAL').fetchone()[0] == 'wal', 'WAL unavailable')
    c.executescript('''CREATE TABLE facts(id INTEGER PRIMARY KEY, target INTEGER NOT NULL, weight INTEGER NOT NULL);
    CREATE TABLE totals(target INTEGER PRIMARY KEY, n INTEGER NOT NULL, weight INTEGER NOT NULL);
    CREATE TABLE meta(generation INTEGER NOT NULL);
    INSERT INTO meta VALUES(0);''')
    c.execute('BEGIN IMMEDIATE')
    c.executemany('INSERT INTO facts VALUES(?,?,?)', ((i,i%16,i%97) for i in range(1,rows+1)))
    c.execute('INSERT INTO totals SELECT target,count(*),sum(weight) FROM facts GROUP BY target')
    c.commit()
    c.execute('PRAGMA wal_checkpoint(TRUNCATE)')
    c.close()
    def write(i, w):
        start=time.perf_counter_ns()
        w.execute('BEGIN IMMEDIATE')
        w.execute('INSERT INTO facts VALUES(?,?,?)',(i,i%16,i%97))
        w.execute('INSERT INTO totals VALUES(?,1,?) ON CONFLICT(target) DO UPDATE SET n=n+1,weight=weight+excluded.weight',(i%16,i%97))
        w.execute('UPDATE meta SET generation=generation+1')
        w.commit()
        return (time.perf_counter_ns()-start)/1e6
    def read_check(r):
        # Generation and both representations belong to the same pinned snapshot.
        g=r.execute('SELECT generation FROM meta').fetchone()[0]
        aggregate=r.execute('SELECT target,count(*),sum(weight) FROM facts GROUP BY target ORDER BY target').fetchall()
        totals=r.execute('SELECT target,n,weight FROM totals ORDER BY target').fetchall()
        require(aggregate==totals,'snapshot rollup drift')
        require(sum(t[1] for t in totals)==rows+g,'generation mismatch')
        return g,totals
    w=connect(path)
    baseline=[write(rows+i,w) for i in range(1,rounds+1)]
    w.close()
    ready=threading.Event(); done=threading.Event(); errors=[]; mixed=[]; scans=[]
    def reader():
        try:
            r=connect(path)
            r.execute('BEGIN'); start=time.perf_counter()
            g=r.execute('SELECT generation FROM meta').fetchone()[0]
            ready.set()
            before=read_check(r)
            require(done.wait(30),'writer did not finish')
            require(read_check(r)==before and before[0]==g,'pinned reader changed')
            scans.append(time.perf_counter()-start)
            r.commit()
            r.execute('BEGIN'); after=read_check(r); r.commit()
            require(after[0]==2*rounds,'fresh reader missed writer commits')
            r.close()
        except BaseException as e:
            errors.append(e); ready.set(); done.set()
    t=threading.Thread(target=reader); t.start()
    try:
        require(ready.wait(10),'reader not ready')
        w=connect(path)
        mixed=[write(rows+i,w) for i in range(rounds+1,2*rounds+1)]
        wal=pathlib.Path(str(path)+'-wal').stat().st_size
        w.close()
    finally:
        done.set(); t.join(40)
    require(not t.is_alive(),'reader timeout')
    if errors: raise errors[0]
    def p95(a): return sorted(a)[(len(a)*95+99)//100-1]
    print(dict(sqlite=sqlite3.sqlite_version,initial_rows=rows,commits_each=rounds,baseline_median_ms=statistics.median(baseline),baseline_p95_ms=p95(baseline),mixed_median_ms=statistics.median(mixed),mixed_p95_ms=p95(mixed),pinned_reader_s=scans[0],wal_bytes=wal,final_rows=rows+2*rounds))
    c=connect(path)
    require(c.execute('PRAGMA integrity_check').fetchone()[0]=='ok','integrity failure')
    c.close()

if __name__=='__main__':
    p=argparse.ArgumentParser(); p.add_argument('--rows',type=int,default=1000000); p.add_argument('--rounds',type=int,default=200); a=p.parse_args()
    if a.rows<16 or a.rounds<20: p.error('need at least 16 rows and 20 rounds')
    with tempfile.TemporaryDirectory() as d:
        run(pathlib.Path(d)/'mixed.sqlite',a.rows,a.rounds)
