"""Reference-only SQLite proof receipt freshness, not solver authentication."""
import itertools
import sqlite3

DDL = '''
CREATE TABLE receipts(id TEXT PRIMARY KEY, outcome TEXT NOT NULL
 CHECK(outcome IN ('UNSAT','SAT','UNKNOWN','NOT_EXECUTED')));
CREATE TABLE receipt_inputs(id TEXT NOT NULL REFERENCES receipts(id),
 name TEXT NOT NULL, digest TEXT NOT NULL, PRIMARY KEY(id,name));
CREATE TABLE current_inputs(name TEXT PRIMARY KEY, digest TEXT NOT NULL);
'''
# Current inputs are an independently supplied inventory for this claim.
# Never infer an authenticated proof from an UNSAT label or a matching digest.
QUERY = '''SELECT r.outcome, CASE
 WHEN NOT EXISTS (SELECT 1 FROM receipt_inputs p WHERE p.id=r.id) THEN 'INCOMPLETE'
 WHEN EXISTS (SELECT 1 FROM receipt_inputs p JOIN current_inputs c USING(name)
              WHERE p.id=r.id AND p.digest<>c.digest)
   OR EXISTS (SELECT 1 FROM current_inputs c WHERE NOT EXISTS
              (SELECT 1 FROM receipt_inputs p WHERE p.id=r.id AND p.name=c.name)) THEN 'STALE'
 WHEN EXISTS (SELECT 1 FROM receipt_inputs p WHERE p.id=r.id AND NOT EXISTS
              (SELECT 1 FROM current_inputs c WHERE c.name=p.name)) THEN 'INCOMPLETE'
 ELSE 'MATCHED_INPUTS' END
 FROM receipts r WHERE r.id=?'''
ROLES = ('source','compiler','cfg','obligation','policy','solver','dependency')
OUTCOMES = ('UNSAT','SAT','UNKNOWN','NOT_EXECUTED')


def require(ok):
    if not ok:
        raise AssertionError('proof receipt freshness mismatch')


def classify(db, receipt):
    row = db.execute(QUERY, (receipt,)).fetchone()
    if row is None:
        return ('UNKNOWN','INCOMPLETE',False)
    return (*row,False)  # This model never grants certification.


def main():
    db = sqlite3.connect(':memory:')
    db.execute('PRAGMA foreign_keys=ON')
    db.executescript(DDL)
    db.executemany('INSERT INTO receipts VALUES (?,?)', [(x,x) for x in OUTCOMES])
    db.execute("INSERT INTO receipts VALUES ('empty','UNSAT')")
    db.executemany('INSERT INTO receipt_inputs VALUES (?,?,?)',
                   [(x,n,'old') for x in OUTCOMES for n in ROLES])
    count = 0
    for states in itertools.product(('same','changed','missing'),repeat=len(ROLES)):
        for extra in (False,True):
            db.execute('DELETE FROM current_inputs')
            db.executemany('INSERT INTO current_inputs VALUES (?,?)',
                           [(n,'old' if s=='same' else 'new') for n,s in zip(ROLES,states) if s!='missing'])
            if extra:
                db.execute("INSERT INTO current_inputs VALUES ('new-dependency','new')")
            expected = ('STALE' if extra or 'changed' in states else
                        'INCOMPLETE' if 'missing' in states else 'MATCHED_INPUTS')
            for outcome in OUTCOMES:
                require(classify(db,outcome)==(outcome,expected,False))
                count += 1
            require(classify(db,'empty')==('UNSAT','INCOMPLETE',False))
            require(classify(db,'absent')==('UNKNOWN','INCOMPLETE',False))
    require(count==17496)
    # Same read transaction sees one current inventory despite a later writer.
    import tempfile
    from pathlib import Path
    with tempfile.TemporaryDirectory() as tmp:
        file = Path(tmp)/'proof.db'
        writer = sqlite3.connect(file)
        writer.execute('PRAGMA journal_mode=WAL')
        writer.executescript(DDL)
        writer.execute("INSERT INTO receipts VALUES ('p','UNSAT')")
        writer.execute("INSERT INTO receipt_inputs VALUES ('p','source','old')")
        writer.execute("INSERT INTO current_inputs VALUES ('source','old')")
        writer.commit()
        reader = sqlite3.connect(file)
        reader.execute('BEGIN')
        require(classify(reader,'p')==('UNSAT','MATCHED_INPUTS',False))
        writer.execute("UPDATE current_inputs SET digest='new'")
        writer.commit()
        require(classify(reader,'p')==('UNSAT','MATCHED_INPUTS',False))
        reader.commit()
        require(classify(reader,'p')==('UNSAT','STALE',False))
        reader.close()
        writer.close()
    db.close()
    print(f'PROOF_RECEIPT_REFERENCE cases={count} wal_snapshots=3 sqlite={sqlite3.sqlite_version} certified=false')


if __name__ == '__main__':
    main()
