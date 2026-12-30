"""Run the exact pilot schema in SQLite; does not execute Rust or authenticate proofs."""
import hashlib
import itertools
import json
import sqlite3
import tempfile
from pathlib import Path

DDL = (Path(__file__).resolve().parent.parent / 'schema/proof_receipts_v1.sql').read_text()
H = lambda s: hashlib.sha256(s.encode()).hexdigest()


def require(ok):
    if not ok:
        raise AssertionError('proof storage invariant failed')


def identity(claim, outcome, inputs):
    return H(json.dumps(['atto-proof-receipt-v1', claim, outcome, sorted(inputs.items())],
                        ensure_ascii=False, separators=(',', ':')))


def record(db, claim, outcome, inputs, fail=False):
    rid = identity(claim, outcome, inputs)
    db.execute('BEGIN IMMEDIATE')
    try:
        db.execute('INSERT INTO proof_receipts_v1 VALUES(?,?,?)', (rid, claim, outcome))
        db.executemany('INSERT INTO proof_receipt_inputs_v1 VALUES(?,?,?)',
                       [(rid, k, v) for k, v in inputs.items()])
        if fail:
            raise ValueError('rollback control')
        db.commit()
    except BaseException:
        db.rollback()
        raise
    return rid


def query(db, claim, name):
    return db.execute('''SELECT r.id FROM proof_receipts_v1 r
        JOIN proof_receipt_inputs_v1 i ON r.id=i.receipt_id
        WHERE r.claim=? AND i.name=? ORDER BY r.id''', (claim, name)).fetchall()


def main():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / 'proof.db'
        db = sqlite3.connect(path)
        db.execute('PRAGMA foreign_keys=ON')
        db.execute('PRAGMA journal_mode=WAL')
        db.executescript(DDL)
        db.executescript(DDL)
        inventory = []
        for claim, outcome, mask in itertools.product(('a','b'), ('UNSAT','SAT','UNKNOWN','NOT_EXECUTED'), range(1,8)):
            inputs = {n:H(n) for i,n in enumerate(('source','cfg','solver')) if mask & (1<<i)}
            rid = record(db,claim,outcome,inputs)
            inventory.append((rid,claim,inputs))
        checks = 0
        for claim, name in itertools.product(('a','b','absent'), ('source','cfg','solver','absent')):
            require(query(db,claim,name)==sorted((r,) for r,c,i in inventory if c==claim and name in i))
            checks += 1
        before = db.execute('SELECT count(*) FROM proof_receipts_v1').fetchone()
        try:
            record(db,'new','UNSAT',{'source':H('new')},True)
        except ValueError:
            pass
        else:
            raise AssertionError('expected rollback')
        require(db.execute('SELECT count(*) FROM proof_receipts_v1').fetchone()==before)
        require(not query(db,'new','source'))
        # Reject malformed outcome/digest and orphan/duplicate input rows.
        r = inventory[0][0]
        controls = [('INSERT INTO proof_receipts_v1 VALUES(?,?,?)',(H('bad'),'a','PROVEN')),
                    ('INSERT INTO proof_receipts_v1 VALUES(?,?,?)',('bad','a','UNSAT')),
                    ('INSERT INTO proof_receipt_inputs_v1 VALUES(?,?,?)',(r,'new','not-digest')),
                    ('INSERT INTO proof_receipt_inputs_v1 VALUES(?,?,?)',(H('absent'),'new',H('v'))),
                    ('INSERT INTO proof_receipt_inputs_v1 VALUES(?,?,?)',(r,'source',H('v')))]
        for sql,args in controls:
            try:
                db.execute(sql,args)
            except sqlite3.IntegrityError:
                db.rollback()
            else:
                raise AssertionError('constraint control was accepted')
        reader = sqlite3.connect(path)
        reader.execute('BEGIN')
        old = query(reader,'a','source')
        new = record(db,'a','UNSAT',{'source':H('later')})
        require(query(reader,'a','source')==old)
        reader.commit()
        require(query(reader,'a','source')==sorted(old+[(new,)]))
        require(not db.execute('PRAGMA foreign_key_check').fetchall())
        require(db.execute('PRAGMA integrity_check').fetchone()==('ok',))
        reader.close()
        db.close()
    print(f'PROOF_STORAGE_SQL_ONLY receipts={len(inventory)} reverse_queries={checks} constraint_controls={len(controls)} rollback=1 wal=2')


if __name__=='__main__':
    main()
