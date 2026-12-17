"""Test-only grouped publication model; no production migration or guest proof."""
import itertools
import sqlite3
import tempfile
from pathlib import Path

SCHEMA = """
CREATE TABLE units(id INTEGER PRIMARY KEY);
CREATE TABLE facts(unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
 kind TEXT NOT NULL, target TEXT NOT NULL);
CREATE INDEX facts_unit ON facts(unit_id);
CREATE TABLE totals(kind TEXT NOT NULL, target TEXT NOT NULL,
 n INTEGER NOT NULL CHECK(typeof(n)='integer' AND n>0), PRIMARY KEY(kind,target));
CREATE TABLE meta(generation INTEGER NOT NULL CHECK(typeof(generation)='integer' AND generation>=0));
INSERT INTO meta VALUES(0);
"""

def check(ok, msg):
    if not ok:
        raise AssertionError(msg)


def inventory(conn):
    return conn.execute('SELECT kind,target,n FROM totals ORDER BY kind,target').fetchall()


def verify(conn):
    expected = conn.execute('SELECT kind,target,count(*) FROM facts GROUP BY kind,target ORDER BY kind,target').fetchall()
    check(inventory(conn) == expected, 'rollup differs from authoritative facts')


def publish(conn, unit, rows, expected_generation, fail=False):
    """Replace or delete a unit under one writer transaction; None deletes it."""
    conn.execute('BEGIN IMMEDIATE')
    try:
        generation = conn.execute('SELECT generation FROM meta').fetchone()[0]
        if type(expected_generation) is not int or expected_generation != generation:
            raise ValueError('stale generation')
        old = conn.execute('SELECT kind,target,count(*) FROM facts WHERE unit_id=? GROUP BY kind,target', (unit,)).fetchall()
        present = conn.execute('SELECT 1 FROM units WHERE id=?', (unit,)).fetchone() is not None
        prior = conn.execute('SELECT kind,target FROM facts WHERE unit_id=? ORDER BY kind,target', (unit,)).fetchall()
        if (rows is None and not present) or (rows is not None and present and sorted(rows) == prior):
            conn.commit()
            return generation
        if generation == 2**63-1:
            raise ValueError('generation exhausted')
        for kind,target,n in old:
            count = conn.execute('SELECT n FROM totals WHERE kind=? AND target=?', (kind,target)).fetchone()
            if count is None or count[0] < n:
                raise ValueError('invalid debit')
            if count[0] == n:
                conn.execute('DELETE FROM totals WHERE kind=? AND target=?', (kind,target))
            else:
                conn.execute('UPDATE totals SET n=n-? WHERE kind=? AND target=?', (n,kind,target))
        conn.execute('DELETE FROM units WHERE id=?', (unit,))
        if rows is not None:
            conn.execute('INSERT INTO units VALUES(?)', (unit,))
            conn.executemany('INSERT INTO facts VALUES(?,?,?)', [(unit,k,t) for k,t in rows])
            for kind,target,n in conn.execute('SELECT kind,target,count(*) FROM facts WHERE unit_id=? GROUP BY kind,target', (unit,)).fetchall():
                conn.execute('INSERT INTO totals VALUES(?,?,?) ON CONFLICT(kind,target) DO UPDATE SET n=n+excluded.n', (kind,target,n))
        conn.execute('UPDATE meta SET generation=?', (generation+1,))
        if fail:
            raise RuntimeError('injected publication failure')
        conn.commit()
        return generation+1
    except BaseException:
        conn.rollback()
        raise


def open_db(path):
    conn=sqlite3.connect(path, isolation_level=None)
    conn.execute('PRAGMA foreign_keys=ON')
    return conn


def main():
    choices=[None, [], [('binding','x')], [('binding','x'),('binding','x')], [('field','x'),('function','x')]]
    actions=list(itertools.product([1,2],choices))
    cases=0
    conn=open_db(':memory:')
    conn.executescript(SCHEMA)
    for sequence in itertools.product(actions, repeat=3):
        conn.executescript('DELETE FROM units; DELETE FROM totals; UPDATE meta SET generation=0;')
        generation=0
        for unit,rows in sequence:
            generation=publish(conn,unit,rows,generation)
            verify(conn)
        before=(inventory(conn),conn.execute('SELECT * FROM facts ORDER BY unit_id,kind,target').fetchall(),generation)
        try:
            publish(conn,3,[('binding','x')],generation,True)
        except RuntimeError:
            pass
        else:
            raise AssertionError('injected failure accepted')
        verify(conn)
        check(before==(inventory(conn),conn.execute('SELECT * FROM facts ORDER BY unit_id,kind,target').fetchall(),conn.execute('SELECT generation FROM meta').fetchone()[0]),'rollback changed state')
        try:
            publish(conn,3,[],generation+1)
        except ValueError:
            pass
        else:
            raise AssertionError('stale writer accepted')
        cases+=1
    conn.close()
    with tempfile.TemporaryDirectory() as tmp:
        path=Path(tmp)/'test.sqlite'
        writer=open_db(path); writer.execute('PRAGMA journal_mode=WAL'); writer.executescript(SCHEMA)
        g=publish(writer,1,[('binding','x')],0)
        reader=open_db(path); reader.execute('BEGIN'); verify(reader); old=inventory(reader)
        g=publish(writer,2,[('binding','x'),('binding','x')],g)
        verify(reader); check(inventory(reader)==old,'old snapshot changed')
        reader.commit(); verify(reader); check(inventory(reader)==[('binding','x',3)],'new snapshot stale')
        writer.execute('UPDATE meta SET generation=?',(2**63-1,))
        check(publish(writer,2,[('binding','x'),('binding','x')],2**63-1)==2**63-1,'no-op at exhaustion rejected')
        try:
            publish(writer,2,None,2**63-1)
        except ValueError:
            pass
        else:
            raise AssertionError('generation overflow accepted')
        verify(writer); reader.close(); writer.close()
    print(f'{cases} sequences; {cases*3} committed/no-op transitions; {cases} rollback and {cases} stale-writer controls; WAL and generation exhaustion passed')

if __name__=='__main__':
    main()
