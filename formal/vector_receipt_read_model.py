"""Independent SQLite reference for reserved-profile read admission."""
import itertools
import sqlite3
import tempfile
from pathlib import Path


def require(condition):
    if not condition:
        raise RuntimeError('receipt read invariant failed')


def admitted(db, scope, profile):
    snapshot = db.execute('SELECT 1 FROM snapshots WHERE scope=? AND profile=?', (scope, profile)).fetchone()
    if snapshot is None:
        return False
    if profile == 'plain':
        return True
    actual = db.execute('SELECT digest FROM entries WHERE scope=? AND profile=? ORDER BY entity', (scope, profile)).fetchall()
    receipt = db.execute('SELECT digest FROM receipts WHERE scope=? AND profile=?', (scope, profile)).fetchone()
    return receipt is not None and actual == [receipt]


def main():
    checks = 0
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'index.sqlite'
        writer = sqlite3.connect(path)
        require(writer.execute('PRAGMA journal_mode=WAL').fetchone() == ('wal',))
        writer.executescript('''CREATE TABLE snapshots(scope TEXT, profile TEXT, PRIMARY KEY(scope,profile));
CREATE TABLE entries(scope TEXT, profile TEXT, entity TEXT, digest TEXT, PRIMARY KEY(scope,profile,entity));
CREATE TABLE receipts(scope TEXT, profile TEXT, digest TEXT, PRIMARY KEY(scope,profile));''')
        reader = sqlite3.connect(path.as_uri()+'?mode=ro', uri=True)
        for profile, snapshot, entries, receipt in itertools.product(('plain','facts','history'), (False,True), ('none','A','B','extra'), ('none','A','B')):
            with writer:
                for table in ('snapshots','entries','receipts'):
                    writer.execute(f'DELETE FROM {table}')
                if snapshot:
                    writer.execute('INSERT INTO snapshots VALUES (?,?)', ('target', profile))
                if entries != 'none':
                    writer.execute('INSERT INTO entries VALUES (?,?,?,?)', ('target',profile,'a', 'A' if entries=='extra' else entries))
                if entries == 'extra':
                    writer.execute('INSERT INTO entries VALUES (?,?,?,?)', ('target',profile,'b','B'))
                if receipt != 'none':
                    writer.execute('INSERT INTO receipts VALUES (?,?,?)', ('target',profile,receipt))
                writer.execute('INSERT INTO receipts VALUES (?,?,?)', ('other',profile,'A'))
            expected = snapshot and (profile == 'plain' or (entries in ('A','B') and receipt == entries))
            require(admitted(reader,'target',profile) == expected)
            checks += 1
        with writer:
            writer.execute('INSERT INTO snapshots VALUES (?,?)', ('race','facts'))
            writer.execute('INSERT INTO entries VALUES (?,?,?,?)', ('race','facts','a','A'))
            writer.execute('INSERT INTO receipts VALUES (?,?,?)', ('race','facts','A'))
        reader.execute('BEGIN')
        require(admitted(reader,'race','facts'))
        with writer:
            writer.execute("DELETE FROM receipts WHERE scope='race'")
        require(admitted(reader,'race','facts'))
        reader.commit()
        require(not admitted(reader,'race','facts'))
        checks += 3
        try:
            with writer:
                writer.execute('INSERT INTO receipts VALUES (?,?,?)', ('race','facts','A'))
                raise ValueError('simulated failed publication')
        except ValueError:
            pass
        require(not admitted(reader,'race','facts'))
        checks += 1
        reader.close()
        writer.close()
    require(checks == 76)
    print(f'{checks} checks passed: scope, receipt presence, inventory equality, WAL snapshot and rollback')


if __name__ == '__main__':
    main()
