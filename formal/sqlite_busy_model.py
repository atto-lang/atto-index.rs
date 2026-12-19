"""Independent SQLite writer admission model; not the Rust Store implementation."""
import sqlite3
import tempfile
from contextlib import closing
from pathlib import Path


def need(ok, why):
    if not ok:
        raise AssertionError(why)


def snapshot(db):
    return tuple(tuple(db.execute(q)) for q in (
        'SELECT generation FROM meta',
        'SELECT id, payload FROM facts ORDER BY id',
        'SELECT generation, digest FROM manifest',
    ))


def exercise(path, mode, stage, commit_holder):
    with closing(sqlite3.connect(path, isolation_level=None, timeout=0)) as writer, \
         closing(sqlite3.connect(path, isolation_level=None, timeout=0)) as holder:
        need(writer.execute('PRAGMA journal_mode=' + mode).fetchone()[0] == mode.lower(), 'journal mode')
        writer.executescript('CREATE TABLE meta(generation INTEGER); INSERT INTO meta VALUES(1);'
                             'CREATE TABLE facts(id INTEGER PRIMARY KEY, payload INTEGER); INSERT INTO facts VALUES(1,1);'
                             'CREATE TABLE manifest(generation INTEGER, digest INTEGER); INSERT INTO manifest VALUES(1,1);')
        before = snapshot(writer)
        holder.execute('BEGIN IMMEDIATE')
        if stage >= 1:
            holder.execute('UPDATE meta SET generation=2')
            holder.execute('UPDATE facts SET payload=2')
        if stage == 2:
            holder.execute('UPDATE manifest SET generation=2,digest=2')
        try:
            writer.execute('BEGIN IMMEDIATE')
        except sqlite3.OperationalError as exc:
            need(exc.sqlite_errorcode == sqlite3.SQLITE_BUSY, 'unexpected admission error')
        else:
            raise AssertionError('competing writer admitted')
        need(not writer.in_transaction, 'failed admission leaked transaction')
        need(snapshot(writer) == before, 'uncommitted holder visible')
        if commit_holder:
            holder.commit()
        else:
            holder.rollback()
        writer.execute('BEGIN IMMEDIATE')
        observed = snapshot(writer)
        if commit_holder and stage == 2:
            need(observed == (((2,),), ((1, 2),), ((2, 2),)), 'committed holder lost')
            writer.rollback()  # stale generation; cannot publish the old candidate
        else:
            need(observed == before, 'rollback or empty commit changed facts')
            writer.execute('UPDATE meta SET generation=2')
            writer.execute('UPDATE facts SET payload=2')
            writer.execute('UPDATE manifest SET generation=2,digest=2')
            writer.commit()
        need(not writer.in_transaction, 'retry leaked transaction')
        need(snapshot(writer) == (((2,),), ((1, 2),), ((2, 2),)), 'final publication')
        need(writer.execute('PRAGMA integrity_check').fetchone() == ('ok',), 'integrity')
    with closing(sqlite3.connect(path)) as reopened:
        need(snapshot(reopened) == (((2,),), ((1, 2),), ((2, 2),)), 'reopen')


def main():
    cases = 0
    with tempfile.TemporaryDirectory() as temp:
        for mode in ('DELETE', 'WAL'):
            for stage, commit_holder in ((0, False), (0, True), (1, False), (2, False), (2, True)):
                exercise(Path(temp) / f'{cases}.db', mode, stage, commit_holder)
                cases += 1
    need(cases == 10, 'incomplete cases')
    print(f'SQLITE_BUSY cases={cases} busy_rejections={cases} stale_rejections=2 sqlite={sqlite3.sqlite_version}')


if __name__ == '__main__':
    main()
