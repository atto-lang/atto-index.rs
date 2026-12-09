"""Execute actual SQLite schema; no Rust or compiler proof claim."""
from pathlib import Path
import sqlite3
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PARENT = (ROOT / 'schema/error_inventory_v1.sql').read_text()
DDL = (ROOT / 'schema/error_rank_candidate_v1.sql').read_text()
A, B, C = 'a'*64, 'b'*64, 'c'*64


def connect(path):
    db = sqlite3.connect(path, isolation_level=None)
    db.execute('PRAGMA foreign_keys=ON')
    db.execute('PRAGMA trusted_schema=OFF')
    return db


def epoch(db, decl):
    return db.execute('SELECT epoch FROM error_rank_epoch_v1 WHERE unit_id=1 AND module_id=0 AND declaration_id=? AND boundary=\'CLOSED\'', (decl,)).fetchone()[0]


def put(db, token, status='UNVERIFIED', wire=b'candidate'):
    db.execute('INSERT INTO error_rank_candidate_v1(epoch,mir_sha256,candidate_sha256,wire,status) VALUES(?,?,?,?,?)', (token,A,C,wire,status))


def denied(db, token, **kwargs):
    try:
        put(db, token, **kwargs)
    except sqlite3.IntegrityError:
        return
    raise AssertionError('invalid publication accepted')


def parent(db, decl, digest=A, wire=b'A'):
    db.execute('INSERT INTO error_path_obligation_v1 VALUES(1,0,?,\'CLOSED\',?,?,?)', (decl,A,digest,wire))


def update(db, decl, digest, wire):
    db.execute('UPDATE error_path_obligation_v1 SET obligation_sha256=?,wire=? WHERE unit_id=1 AND declaration_id=?', (digest,wire,decl))


def present(db, token):
    return db.execute('SELECT count(*) FROM error_rank_candidate_v1 WHERE epoch=?', (token,)).fetchone()[0]


def main():
    with tempfile.TemporaryDirectory() as tmp:
        db = connect(Path(tmp)/'test.db')
        db.execute('PRAGMA journal_mode=WAL')
        db.execute('CREATE TABLE units(id INTEGER PRIMARY KEY)')
        db.executescript(PARENT)
        db.execute('INSERT INTO units VALUES(1)')
        db.execute('INSERT INTO error_inventory_v1 VALUES(1,0,0,?,NULL,\'STRICT\',?,?,?)', (A,A,b'sites',b'calls'))
        for d in (0,1):
            db.execute('INSERT INTO error_path_inventory_v1 VALUES(1,0,?,\'CLOSED\',?,?,?)', (d,A,A,b'path'))
            parent(db,d)
        db.executescript(DDL)  # backfill existing parents
        sibling=epoch(db,1)
        put(db,sibling)
        peer=connect(Path(tmp)/'test.db')
        counts={'aba':0,'stale':0,'rollback':0,'sibling':0,'noop':0,'cascade':0,'backfill':0}
        for _ in range(128):
            old=epoch(db,0)
            put(db,old)
            db.executescript(DDL)
            assert epoch(db,0)==old and present(db,old)==1
            counts['backfill']+=1
            update(db,0,A,b'A')
            assert epoch(db,0)==old and present(db,old)==1
            counts['noop']+=1
            db.execute('BEGIN IMMEDIATE')
            update(db,0,B,b'B')
            assert epoch(db,0)>old and present(db,old)==0
            assert epoch(peer,0)==old and present(peer,old)==1
            db.execute('ROLLBACK')
            assert epoch(db,0)==old and present(db,old)==1
            counts['rollback']+=1
            # A -> B -> A through committed changes; exact same digest/bytes return.
            update(db,0,B,b'B'); mid=epoch(db,0)
            update(db,0,A,b'A'); new=epoch(db,0)
            assert old<mid<new and present(db,old)==0
            counts['aba']+=1
            denied(peer,old); denied(peer,mid); counts['stale']+=2
            assert epoch(peer,1)==sibling and present(peer,sibling)==1
            counts['sibling']+=1
            put(peer,new)
            # Different bytes under the same claimed digest invalidate too.
            update(db,0,A,b'changed')
            assert epoch(db,0)>new and not present(db,new)
            update(db,0,A,b'A')
            token=epoch(db,0); put(db,token)
            # Parent path replacement cascades to obligation, epoch, candidate.
            db.execute('UPDATE error_path_inventory_v1 SET wire=? WHERE declaration_id=0', (b'changed',))
            assert not present(db,token)
            denied(peer,token); counts['stale']+=1
            db.execute('UPDATE error_path_inventory_v1 SET wire=? WHERE declaration_id=0', (b'path',))
            parent(db,0)
            assert epoch(db,0)>token
            counts['cascade']+=1
        current=epoch(db,0)
        denied(db,current,status='VERIFIED')
        denied(db,current,wire=b'')
        denied(db,current,wire=b'x'*65537)
        put(db,current)
        denied(db,current)  # one candidate per incarnation
        db.execute('DELETE FROM units WHERE id=1')
        assert db.execute('SELECT count(*) FROM error_rank_epoch_v1').fetchone()[0]==0
        assert db.execute('SELECT count(*) FROM error_rank_candidate_v1').fetchone()[0]==0
        assert not db.execute('PRAGMA foreign_key_check').fetchall()
        assert set(counts.values())=={128,384},counts
        peer.close(); db.close()
        print('CBC_RANK_EPOCH_PASS '+ ' '.join(f'{k}={v}' for k,v in counts.items())+' controls=5')


if __name__=='__main__':
    main()
