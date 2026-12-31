"""Execute exact publication SQL against real SQLite, not a Rust test."""
from pathlib import Path
import hashlib
import sqlite3
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = ROOT / 'schema'
INSERT = (SCHEMA / 'error_rank_candidate_insert_v1.sql').read_text()
A, B = 'a'*64, 'b'*64

def connect(path):
    db = sqlite3.connect(path, isolation_level=None)
    db.execute('PRAGMA foreign_keys=ON')
    db.execute('PRAGMA trusted_schema=OFF')
    return db

def token(db, decl):
    return db.execute('SELECT epoch FROM error_rank_epoch_v1 WHERE declaration_id=?', (decl,)).fetchone()[0]

def put(db, epoch, decl, digest=A, wire=b'candidate', mir=A):
    sha = hashlib.sha256(wire).hexdigest()
    return db.execute(INSERT, (epoch,1,0,decl,'CLOSED',mir,sha,wire,digest)).rowcount

def row(db, epoch):
    return db.execute('SELECT mir_sha256,candidate_sha256,wire,status FROM error_rank_candidate_v1 WHERE epoch=?', (epoch,)).fetchone()

def main():
    with tempfile.TemporaryDirectory() as tmp:
        db = connect(Path(tmp)/'store.db')
        db.execute('PRAGMA journal_mode=WAL')
        db.execute('CREATE TABLE units(id INTEGER PRIMARY KEY)')
        db.executescript((SCHEMA/'error_inventory_v1.sql').read_text())
        db.executescript((SCHEMA/'error_rank_candidate_v1.sql').read_text())
        db.execute('INSERT INTO units VALUES(1)')
        db.execute("INSERT INTO error_inventory_v1 VALUES(1,0,0,?,NULL,'STRICT',?,?,?)", (A,A,b'sites',b'calls'))
        for d in (0,1):
            db.execute("INSERT INTO error_path_inventory_v1 VALUES(1,0,?,'CLOSED',?,?,?)", (d,A,A,b'path'))
            db.execute("INSERT INTO error_path_obligation_v1 VALUES(1,0,?,'CLOSED',?,?,?)", (d,A,A,b'A'))
        peer=connect(Path(tmp)/'store.db')
        sibling=token(db,1)
        assert put(db,sibling,1)==1
        cases=0
        for i in range(256):
            old=token(db,0)
            # Wrong declaration, stale digest and wrong epoch cannot publish.
            assert put(db,sibling,0)==0
            assert put(db,old,0,B)==0
            assert put(db,old+1000000,0)==0
            assert row(db,old) is None
            cases+=3
            # Uncommitted insertion is invisible, rollback makes it absent.
            db.execute('BEGIN IMMEDIATE')
            assert put(db,old,0)==1
            assert row(peer,old) is None
            db.execute('ROLLBACK')
            assert row(db,old) is None
            cases+=1
            # Competing writer after first commit never replaces bytes.
            assert put(db,old,0)==1
            first=row(db,old)
            assert first==(A,hashlib.sha256(b'candidate').hexdigest(),b'candidate','UNVERIFIED')
            assert put(peer,old,0)==0
            assert put(peer,old,0,wire=b'different',mir=B)==0
            assert row(peer,old)==first
            cases+=3
            # Exact original digest and bytes reappear, but epoch never does.
            db.execute('UPDATE error_path_obligation_v1 SET obligation_sha256=?,wire=? WHERE declaration_id=0',(B,b'B'))
            mid=token(db,0)
            db.execute('UPDATE error_path_obligation_v1 SET obligation_sha256=?,wire=? WHERE declaration_id=0',(A,b'A'))
            fresh=token(db,0)
            assert old<mid<fresh and row(db,old) is None
            assert put(peer,old,0)==0 and put(peer,mid,0)==0
            assert row(db,fresh) is None and row(peer,sibling) is not None
            cases+=3
        assert cases==2560
        assert not db.execute('PRAGMA foreign_key_check').fetchall()
        peer.close(); db.close()
        print(f'CBC_RANK_PUBLICATION_PASS rounds=256 checks={cases}')

if __name__=='__main__':
    main()
