"""Actual SQLite reference transactions, not execution of Rust."""
import sqlite3,tempfile,pathlib,itertools,subprocess,sys,hashlib
schema=(pathlib.Path(__file__).resolve().parents[1]/'schema/dependency_manifest_v1.sql').read_text()
def require(ok):
    if not ok:raise AssertionError('combined publication invariant')
b=schema.encode(); require(hashlib.sha1(b'blob '+str(len(b)).encode()+b'\0'+b).hexdigest()=='d212cb4ca51282ed8ba77842fed8e5cdd3575b00')
def setup(path):
    d=sqlite3.connect(path);d.execute('pragma journal_mode=WAL');d.execute('pragma synchronous=FULL');d.execute('pragma foreign_keys=on');d.executescript(schema+"""create table facts(id text primary key, value text); create table meta(g integer); insert into meta values(1); insert into facts values('a','old'),('stable','unchanged'); insert into dep_declaration_v1 values('a','i','b','s'),('stable','i','b','s'); insert into dep_snapshot_v1 values(1,1,'cfg','old');""");d.commit();return d
def snap(d):return tuple(tuple(d.execute(q)) for q in ['select * from meta','select * from facts order by id','select * from dep_declaration_v1 order by id','select * from dep_snapshot_v1','select * from dep_consumed_v1 order by owner,target,dimension'])
def transition(d,flags,reader):
    base,final,receipt,late,stale,foreign=flags
    d.execute('begin immediate')
    try:
        if not base or stale:raise ValueError('base')
        d.execute("update facts set value='new' where id='a'");d.execute('update meta set g=2')
        if not final or not receipt:raise ValueError('manifest')
        d.execute("update dep_declaration_v1 set implementation_sha256='new' where id='a'")
        if foreign:d.execute("insert into dep_consumed_v1 values('a','missing','interface','i')")
        if late:raise ValueError('late')
        d.execute("update dep_snapshot_v1 set fact_generation=2,facts_sha256='new'")
        require(snap(reader)[0]==((1,),))
        d.commit();return True
    except (ValueError,sqlite3.IntegrityError):d.rollback();return False
with tempfile.TemporaryDirectory() as tmp:
    count=0
    for flags in itertools.product([False,True],repeat=6):
        path=pathlib.Path(tmp)/f'{count}.db';d=setup(path);old=snap(d);r=sqlite3.connect(path);r.execute('begin');require(snap(r)==old)
        stable=d.execute("select rowid from dep_declaration_v1 where id='stable'").fetchone()
        passed=transition(d,flags,r);expected=flags==(True,True,True,False,False,False);require(passed==expected)
        require(snap(r)==old);r.commit();require(snap(r)==snap(d))
        if expected:require(snap(d)[0]==((2,),) and snap(d)[3][0][1]==2)
        else:require(snap(d)==old)
        require(d.execute("select rowid from dep_declaration_v1 where id='stable'").fetchone()==stable)
        r.close();d.close();count+=1
    require(count==64)
    print(f'{count}/{count} actual SQLite transactions: 1 committed, 63 rolled back; concurrent readers consistent')
    path=pathlib.Path(tmp)/'kill.db';d=setup(path);old=snap(d)
    code="import sqlite3,sys,time; d=sqlite3.connect(sys.argv[1]); d.execute('begin immediate'); d.execute(\"update facts set value='new' where id='a'\"); d.execute('update meta set g=2'); d.execute(\"update dep_snapshot_v1 set fact_generation=2,facts_sha256='new'\"); print('ready',flush=True); time.sleep(60)"
    p=subprocess.Popen([sys.executable,'-c',code,str(path)],stdout=subprocess.PIPE)
    try:
        require(p.stdout.readline()==b'ready\n');p.kill();require(p.wait()==-9);require(snap(d)==old);require(d.execute('pragma integrity_check').fetchone()==('ok',))
    finally:
        if p.poll() is None:p.kill();p.wait()
        p.stdout.close();d.close()
    print('SIGKILL before commit: facts and manifest unchanged; integrity_check ok')
