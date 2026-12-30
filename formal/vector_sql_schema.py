"""Execute the vector store's actual DDL; independent SQL reference, not Rust."""
import re
import sqlite3
import struct
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TABLES = ('vector_snapshots_v1', 'vector_entries_v1', 'vector_graph_v1', 'vector_cache_v1')
A = ('repo-A', '1' * 40, 'model', 'revision', 'template', 2)
DIGEST = 'a' * 64
V = struct.pack('<ff', 1, 0)
W = struct.pack('<ff', 0, 1)


def require(condition):
    if not condition:
        raise RuntimeError('vector SQL invariant failed')


def schema(path):
    matches = re.findall(r'const SCHEMA:\s*&str\s*=\s*"([^"]*)";', path.read_text(encoding='utf-8'))
    require(len(matches) == 1)
    return matches[0]


def cache_key(scope):
    return (scope[0], *scope[2:], DIGEST)


def publish(db, scope, vector=V, fail_at=None):
    with db:
        db.execute('BEGIN IMMEDIATE')
        db.execute('INSERT INTO vector_cache_v1 VALUES (?,?,?,?,?,?,?) ON CONFLICT DO NOTHING', (*cache_key(scope), vector))
        stored = db.execute('SELECT embedding FROM vector_cache_v1 WHERE repository=? AND model=? AND revision=? AND template=? AND dimensions=? AND input_sha256=?', cache_key(scope)).fetchone()
        if stored != (vector,):
            raise ValueError('conflicting cache')
        if fail_at == 1:
            raise ValueError('injected failure')
        db.execute('INSERT INTO vector_snapshots_v1 VALUES (?,?,?,?,?,?)', scope)
        if fail_at == 2:
            raise ValueError('injected failure')
        db.execute('INSERT INTO vector_entries_v1 VALUES (?,?,?,?,?,?,?,?,?,?)', (*scope, 'file', 'a.atto', DIGEST, vector))
        if fail_at == 3:
            raise ValueError('injected failure')
        db.execute('INSERT INTO vector_graph_v1 VALUES (?,?,?,?,?,?,?)', (*scope, '[]'))
        if fail_at == 4:
            raise ValueError('injected failure')


def counts(db):
    return tuple(db.execute('SELECT count(*) FROM ' + table).fetchone()[0] for table in TABLES)


def reject(call):
    try:
        call()
    except (ValueError, sqlite3.IntegrityError):
        return
    raise RuntimeError('invalid SQL publication admitted')


def main():
    checks = 0
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'index.sqlite'
        writer = sqlite3.connect(path)
        writer.execute('PRAGMA foreign_keys=ON')
        require(writer.execute('PRAGMA journal_mode=WAL').fetchone() == ('wal',))
        writer.executescript(schema(ROOT / 'src/vector_snapshot.rs'))
        writer.executescript(schema(ROOT / 'src/vector_snapshot/graph.rs'))
        reader = sqlite3.connect(path.as_uri() + '?mode=ro', uri=True)
        for fail_at in (1, 2, 3, 4):
            reject(lambda: publish(writer, A, fail_at=fail_at))
            require(counts(reader) == (0, 0, 0, 0))
            checks += 1
        for table, args in (('vector_entries_v1', (*A, 'file', 'a.atto', DIGEST, V)), ('vector_graph_v1', (*A, '[]'))):
            reject(lambda: writer.execute('INSERT INTO ' + table + ' VALUES (' + ','.join('?' for _ in args) + ')', args))
            writer.rollback()
            checks += 1
        publish(writer, A)
        require(counts(reader) == (1, 1, 1, 1))
        checks += 1
        for i, value in enumerate(('repo-B', '2' * 40, 'other-model', 'other-revision', 'other-template', 3)):
            if i == 5:
                continue  # dimension-specific blobs tested below
            scope = A[:i] + (value,) + A[i+1:]
            reader.execute('BEGIN')
            old = counts(reader)
            publish(writer, scope)
            require(counts(reader) == old)
            reader.commit()
            require(counts(reader)[:3] == tuple(x+1 for x in old[:3]))
            require(counts(reader)[3] == old[3] + (i != 1))
            checks += 3
        next_scope = (A[0], '3' * 40, *A[2:])
        old = counts(reader)
        reject(lambda: publish(writer, next_scope, W))
        require(counts(reader) == old)
        checks += 1
        for bad in (b'', b'1234', b'123456789'):
            scope = ('invalid-length', '4' * 40, *A[2:])
            reject(lambda: publish(writer, scope, bad))
            require(counts(reader) == old)
            reject(lambda: writer.execute('INSERT INTO vector_entries_v1 VALUES (?,?,?,?,?,?,?,?,?,?)', (*A, 'file', 'bad.atto', DIGEST, bad)))
            writer.rollback()
            require(counts(reader) == old)
            checks += 2
        for dim in (0, 4097):
            invalid = (*A[:5], dim)
            reject(lambda: writer.execute('INSERT INTO vector_snapshots_v1 VALUES (?,?,?,?,?,?)', invalid))
            writer.rollback()
            require(counts(reader) == old)
            checks += 1
        scope = (*A[:5], 3)
        publish(writer, scope, struct.pack('<fff', 1, 0, 0))
        require(counts(reader) == tuple(x+1 for x in old))
        checks += 1
        with writer:
            writer.execute('DELETE FROM vector_snapshots_v1 WHERE repository=? AND commit_id=? AND model=? AND revision=? AND template=? AND dimensions=?', A)
        require(counts(reader) == tuple(x-1 if i < 3 else x for i,x in enumerate(tuple(x+1 for x in old))))
        require(writer.execute('PRAGMA foreign_key_check').fetchall() == [])
        checks += 2
        reader.close()
        writer.close()
    require(checks == 34)
    print(f'{checks} actual-DDL SQL reference checks passed (SQLite {sqlite3.sqlite_version})')


if __name__ == '__main__':
    main()
