"""SQLite reference for atomic fact/manifest recovery on capacity failure.
Synthetic tables; not execution of AttoIndex's Rust Store.
"""
import sqlite3
import tempfile
from pathlib import Path
from contextlib import closing


def need(ok, why):
    if not ok:
        raise AssertionError(why)


def snapshot(db):
    return tuple(tuple(db.execute(q)) for q in (
        'SELECT generation FROM meta',
        'SELECT id, payload FROM facts ORDER BY id',
        'SELECT generation, digest FROM manifest',
    ))


def exercise(path, mode, failure_stage, extra_pages):
    db = sqlite3.connect(path, isolation_level=None, timeout=0)
    reader = None
    try:
        # Page size must be selected before WAL creates the database header.
        db.execute('PRAGMA page_size=1024')
        need(db.execute('PRAGMA journal_mode=' + mode).fetchone()[0] == mode.lower(), 'journal mode')
        db.executescript('CREATE TABLE meta(generation INTEGER); INSERT INTO meta VALUES(1);'
                         'CREATE TABLE facts(id INTEGER PRIMARY KEY, payload BLOB); INSERT INTO facts VALUES(1, x\'01\');'
                         'CREATE TABLE manifest(generation INTEGER, digest BLOB); INSERT INTO manifest VALUES(1,x\'01\');')
        need(db.execute('PRAGMA page_size').fetchone() == (1024,), 'effective page size')
        before = snapshot(db)
        pages = db.execute('PRAGMA page_count').fetchone()[0]
        original_max = db.execute('PRAGMA max_page_count').fetchone()[0]
        need(db.execute(f'PRAGMA max_page_count={pages + extra_pages}').fetchone()[0] == pages + extra_pages, 'capacity limit')
        if mode == 'WAL':
            reader = sqlite3.connect(path, isolation_level=None, timeout=0)
            reader.execute('BEGIN')
            need(snapshot(reader) == before, 'initial reader')
        db.execute('BEGIN IMMEDIATE')
        db.execute('UPDATE meta SET generation=2')
        db.execute("UPDATE facts SET payload=x'02' WHERE id=1")
        stage = 'facts'
        try:
            if failure_stage == 'facts':
                db.execute('INSERT INTO facts VALUES(2, zeroblob(1048576))')
            stage = 'manifest'
            db.execute("UPDATE manifest SET generation=2, digest=x'02'")
            if failure_stage == 'manifest':
                db.execute('UPDATE manifest SET digest=zeroblob(1048576)')
            db.execute('COMMIT')
        except sqlite3.Error as exc:
            need(failure_stage is not None and stage == failure_stage, 'failure at wrong stage')
            need(exc.sqlite_errorcode == sqlite3.SQLITE_FULL, 'wrong SQLite failure: ' + str(exc))
            if db.in_transaction:
                db.rollback()
            need(snapshot(db) == before, 'partial failed publication')
        else:
            need(failure_stage is None, 'capacity failure not triggered')
            need(snapshot(db) == (((2,),), ((1, b'\x02'),), ((2,b'\x02'),)), 'success control')
        # Failed publication must release its write transaction. A second
        # connection must observe the unchanged snapshot and acquire the lock.
        need(not db.in_transaction, 'publication left transaction open')
        if failure_stage is not None:
            with closing(sqlite3.connect(path, isolation_level=None, timeout=0)) as competitor:
                competitor.execute('BEGIN IMMEDIATE')
                need(snapshot(competitor) == before, 'competitor observed partial publication')
                competitor.rollback()
            # Restore capacity and retry on the original writer while the WAL
            # reader (if present) still holds the original snapshot.
            need(db.execute(f'PRAGMA max_page_count={original_max}').fetchone()[0] == original_max,
                 'capacity restore')
            db.execute('BEGIN IMMEDIATE')
            need(snapshot(db) == before, 'retry base mismatch')
            db.execute('UPDATE meta SET generation=2')
            db.execute("UPDATE facts SET payload=x'02' WHERE id=1")
            db.execute("UPDATE manifest SET generation=2, digest=x'02'")
            db.execute('COMMIT')
            need(not db.in_transaction, 'retry left transaction open')
            need(snapshot(db) == (((2,),), ((1, b'\x02'),), ((2,b'\x02'),)), 'retry did not publish exact state')
        expected = snapshot(db)
        if reader is not None:
            need(snapshot(reader) == before, 'reader snapshot changed')
            reader.commit()
            need(snapshot(reader) == expected, 'reader did not refresh')
            reader.close()
            reader = None
        need(db.execute('PRAGMA integrity_check').fetchone() == ('ok',), 'integrity')
        db.close()
        db = None
        with closing(sqlite3.connect(path)) as reopened:
            need(snapshot(reopened) == expected, 'reopen mismatch')
        return failure_stage is not None
    finally:
        if reader is not None:
            reader.close()
        if db is not None:
            db.close()


def main():
    cases = failures = 0
    with tempfile.TemporaryDirectory() as temp:
        for mode in ('DELETE', 'WAL'):
            for extra in (0, 1, 2, 4, 8, 16):
                for stage in ('facts', 'manifest', None):
                    failures += exercise(Path(temp) / f'{cases}.db', mode, stage, extra)
                    cases += 1
    need((cases, failures) == (36, 24), 'incomplete cases')
    print(f'SQLITE_CAPACITY cases={cases} full_rollbacks={failures} success_controls={cases-failures} recovered_retries={failures} competitor_lock_checks={failures} sqlite={sqlite3.sqlite_version}')


if __name__ == '__main__':
    main()
