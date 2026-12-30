"""SQLite DDL/trigger regression, not execution of Rust store or compiler."""
import hashlib
import sqlite3
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent / 'schema'
if not root.is_dir():
    root = Path(__file__).resolve().parent
schema = (root / 'error_inventory_v1.sql').read_text()
rank = (root / 'error_rank_candidate_v1.sql').read_text()
insert = (root / 'error_rank_candidate_insert_v1.sql').read_text()
sha = lambda b: hashlib.sha256(b).hexdigest()
tables = ['error_obligation_inventory_v1', 'error_path_obligation_v1', 'error_rank_epoch_v1', 'error_rank_candidate_v1']
checks = 0

def check(condition):
    global checks
    assert condition
    checks += 1

with tempfile.TemporaryDirectory() as tmp:
    db = Path(tmp) / 'test.sqlite'
    a = sqlite3.connect(db, isolation_level=None)
    b = sqlite3.connect(db, isolation_level=None)
    for conn in (a,b):
        conn.execute('PRAGMA foreign_keys=ON')
        conn.execute('PRAGMA journal_mode=WAL')
    a.execute('CREATE TABLE units(id INTEGER PRIMARY KEY)')
    a.executescript(schema + rank)
    key = (1,0,0,'CLOSED')
    sibling = (1,0,0,'CALLABLE')
    g = sha(b'graph')
    pa = sha(b'path-a')
    pb = sha(b'path-b')
    ob = sha(b'dense')
    sp = sha(b'sparse')
    rr = sha(b'rank')
    a.execute('INSERT INTO units VALUES(1)')
    a.execute('INSERT INTO error_inventory_v1 VALUES(1,1,1,?,NULL,\'STRICT\',?,?,?)',(g,g,b'sites',b'calls'))
    def path_insert(k):
        a.execute('INSERT INTO error_path_inventory_v1 VALUES(?,?,?,?,?,?,?)',(*k,g,pa,b'path-a'))
    def attach(k):
        a.execute('INSERT INTO error_obligation_inventory_v1 VALUES(?,?,?,?,?,?,?)',(*k,pa,sp,b'sparse'))
        a.execute('INSERT INTO error_path_obligation_v1 VALUES(?,?,?,?,?,?,?)',(*k,pa,ob,b'dense'))
        epoch = a.execute('SELECT epoch FROM error_rank_epoch_v1 WHERE unit_id=? AND module_id=? AND declaration_id=? AND boundary=?',k).fetchone()[0]
        check(a.execute(insert,(epoch,*k,g,rr,b'rank',ob)).rowcount == 1)
        return epoch
    def counts(conn):
        return tuple(conn.execute('SELECT count(*) FROM '+t).fetchone()[0] for t in tables)
    def replace(digest,wire):
        a.execute('UPDATE error_path_inventory_v1 SET wire_sha256=?,wire=? WHERE unit_id=? AND module_id=? AND declaration_id=? AND boundary=?',(digest,wire,*key))
    path_insert(key)
    path_insert(sibling)
    sibling_epoch = attach(sibling)
    prior = attach(key)
    for _ in range(128):
        check(counts(b)==(2,2,2,2))
        # An identical rewrite is not a new incarnation.
        replace(pa,b'path-a')
        check(counts(b)==(2,2,2,2))
        # Reader sees committed old children until writer commits.
        a.execute('BEGIN IMMEDIATE')
        replace(pb,b'path-b')
        check(counts(a)==(1,1,1,1))
        check(counts(b)==(2,2,2,2))
        a.rollback()
        check(counts(b)==(2,2,2,2))
        replace(pb,b'path-b')
        check(counts(b)==(1,1,1,1))
        replace(pa,b'path-a')
        check(counts(b)==(1,1,1,1))
        current = attach(key)
        check(current > prior)
        check(a.execute(insert,(prior,*key,g,rr,b'rank',ob)).rowcount==0)
        check(a.execute(insert,(current,*key,g,sha(b'other'),b'other',ob)).rowcount==0)
        check(a.execute('SELECT epoch FROM error_rank_epoch_v1 WHERE boundary=\'CALLABLE\'').fetchone()[0]==sibling_epoch)
        check(a.execute('PRAGMA foreign_key_check').fetchall()==[])
        prior = current
    a.execute('DELETE FROM units WHERE id=1')
    check(counts(b)==(0,0,0,0))
    a.close()
    b.close()
print(f'SQLite {sqlite3.sqlite_version}: 128 rewrite/rollback/ABA rounds; {checks} checks passed')
