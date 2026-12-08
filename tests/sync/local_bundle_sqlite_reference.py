"""Real SQLite DDL subset reference, not Rust ingestion or remote sync."""
from hashlib import sha256
from pathlib import Path
import itertools
import sqlite3
import tempfile

source = (Path(__file__).resolve().parents[2] / 'src/store.rs').read_text()
ddl = '\n'.join(source.split('CREATE TABLE IF NOT EXISTS ' + name + ' (', 1)[1].split(');', 1)[0].join(['CREATE TABLE IF NOT EXISTS ' + name + ' (', ');']) for name in ('meta', 'units', 'unit_fact_receipts', 'unit_local_fact_bundles'))

def check(condition, message):
    if not condition:
        raise RuntimeError(message)

def open_db(path):
    db = sqlite3.connect(path, isolation_level=None)
    db.execute('PRAGMA foreign_keys=ON')
    db.execute('PRAGMA journal_mode=WAL')
    db.execute('PRAGMA synchronous=FULL')
    return db

def snapshot(db):
    return tuple(tuple(db.execute('SELECT * FROM '+t+' ORDER BY 1')) for t in ('meta','units','unit_fact_receipts','unit_local_fact_bundles'))

def put(db, uid, payload, generation, accepted=True):
    db.execute('DELETE FROM units WHERE id=?', (uid,))
    db.execute('INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation) VALUES(?,?,?,?,?,?,?,?,?)', (uid,str(uid),sha256(payload).hexdigest(),'fixture','1','v1','accepted' if accepted else 'rejected',1,generation))
    db.execute('INSERT INTO unit_fact_receipts VALUES(?,?)',(uid,sha256(payload).hexdigest()))
    if accepted:
        db.execute('INSERT INTO unit_local_fact_bundles VALUES(?,?,?)',(uid,sha256(payload).hexdigest(),payload))

def run():
    cases=commits=rollbacks=0
    with tempfile.TemporaryDirectory() as tmp:
        path=Path(tmp)/'test.sqlite'
        writer=open_db(path)
        writer.executescript(ddl)
        reader=open_db(path)
        for states, next_states, fault in itertools.product(itertools.product(range(3),repeat=2),itertools.product(range(3),repeat=2),range(4)):
            writer.execute('BEGIN IMMEDIATE')
            writer.execute('DELETE FROM units')
            writer.execute("INSERT OR REPLACE INTO meta VALUES('generation','1')")
            for i,s in enumerate(states,1):
                if s: put(writer,i,b'old'+bytes([i]),1,s==1)
            writer.commit()
            before=snapshot(writer)
            reader.execute('BEGIN')
            check(snapshot(reader)==before,'initial reader')
            writer.execute('BEGIN IMMEDIATE')
            for i,s in enumerate(next_states,1):
                writer.execute('DELETE FROM units WHERE id=?',(i,))
                if s: put(writer,i,b'new'+bytes([i]),2,s==1)
                if fault==i: break
            if fault not in (1,2): writer.execute("UPDATE meta SET value='2' WHERE key='generation'")
            if fault: writer.rollback(); rollbacks+=1
            else: writer.commit(); commits+=1
            check(snapshot(reader)==before,'WAL snapshot changed')
            reader.commit()
            after=snapshot(writer)
            check(snapshot(reader)==after,'reader failed to advance')
            if fault: check(after==before,'partial publication')
            else:
                check(after[0]==(('generation','2'),),'generation')
                check({row[0] for row in after[3]}=={i for i,s in enumerate(next_states,1) if s==1},'bundle inventory')
                check(all(row[1]==sha256(row[2]).hexdigest() for row in after[3]),'payload digest')
            check(not writer.execute('PRAGMA foreign_key_check').fetchall(),'dangling row')
            cases+=1
        writer.execute('BEGIN IMMEDIATE')
        writer.execute('DELETE FROM units')
        put(writer,1,b'valid',3)
        writer.commit()
        controls=0
        for uid,digest,payload in [(9,'a'*64,b'x'),(1,'A'*64,b'x'),(1,'a'*63,b'x'),(1,'a'*64,b''),(1,'a'*64,'text')]:
            writer.execute('BEGIN IMMEDIATE')
            writer.execute('DELETE FROM unit_local_fact_bundles')
            try: writer.execute('INSERT INTO unit_local_fact_bundles VALUES(?,?,?)',(uid,digest,payload))
            except sqlite3.IntegrityError: controls+=1
            else: raise RuntimeError('invalid bundle admitted')
            finally: writer.rollback()
        check(controls==5 and cases==324,'inventory')
        reader.close(); writer.close()
    print(f'{cases} SQLite transitions: {commits} commits, {rollbacks} rollbacks; {controls} negative controls')

if __name__=='__main__': run()
