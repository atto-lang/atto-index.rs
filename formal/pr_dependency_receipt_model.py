"""Independent synthetic SQLite reference, not native Rust execution."""
import hashlib
import itertools
import json
import sqlite3
import tempfile
from pathlib import Path


def sha(value):
    return hashlib.sha256(json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()).hexdigest()


def check(value, message):
    if not value:
        raise RuntimeError(message)


def read(db):
    state = db.execute('SELECT static_id, static_manifest, config, facts, generation FROM current_state').fetchone()
    published = db.execute('SELECT config, facts, generation FROM publication').fetchone()
    if published != state[2:]:
        return None
    rows = []
    for key, interface, implementation, analysis in db.execute('SELECT * FROM declarations ORDER BY id COLLATE BINARY'):
        edges = db.execute("SELECT target, dimension, consumed FROM edges WHERE owner=? ORDER BY target COLLATE BINARY, CASE dimension WHEN 'interface' THEN 0 WHEN 'implementation' THEN 1 ELSE 2 END, consumed COLLATE BINARY", (key,)).fetchall()
        rows.append((key, interface, implementation, analysis, edges))
    return (*state[:4], sha(('atto-pr-dependency-manifest-v1', rows)))


def verify():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / 'receipt.sqlite'
        writer = sqlite3.connect(path, isolation_level=None)
        writer.execute('PRAGMA journal_mode=WAL')
        writer.executescript('''CREATE TABLE current_state(static_id,static_manifest,config,facts,generation);
        CREATE TABLE publication(config,facts,generation);
        CREATE TABLE declarations(id PRIMARY KEY,interface,implementation,analysis);
        CREATE TABLE edges(owner,target,dimension,consumed);
        INSERT INTO current_state VALUES ('s','m','c','f',1);
        INSERT INTO publication VALUES ('c','f',1);
        INSERT INTO declarations VALUES ('u::a/0','ai','am','aa'),('u::b/0','bi','bm','ba');
        INSERT INTO edges VALUES ('u::a/0','u::b/0','interface','bi');''')
        original = read(writer)
        cases = 0
        for mask in itertools.product((False, True), repeat=10):
            writer.execute('BEGIN')
            for i, field in enumerate(('static_id','static_manifest','config','facts','generation')):
                if mask[i]:
                    writer.execute(f'UPDATE current_state SET {field}=?', ('changed',))
            for i, field in enumerate(('config','facts','generation'), 5):
                if mask[i]:
                    writer.execute(f'UPDATE publication SET {field}=?', ('other',))
            if mask[8]:
                writer.execute("UPDATE declarations SET analysis='changed' WHERE id='u::a/0'")
            if mask[9]:
                writer.execute("UPDATE edges SET dimension='implementation',consumed='bm'")
            check((read(writer) == original) == (not any(mask)), 'mutation admission mismatch')
            writer.execute('ROLLBACK')
            cases += 1
        reader = sqlite3.connect(path, isolation_level=None)
        reader.execute('BEGIN')
        check(read(reader) == original, 'initial snapshot')
        writer.execute('BEGIN IMMEDIATE')
        writer.execute("UPDATE current_state SET static_id='s2',facts='f2',generation=2")
        writer.execute("UPDATE publication SET facts='f2',generation=2")
        writer.execute("UPDATE declarations SET analysis='new' WHERE id='u::a/0'")
        writer.execute('COMMIT')
        check(read(reader) == original, 'reader mixed generations')
        reader.execute('COMMIT')
        check(read(reader) != original, 'stale receipt admitted')
        reader.close()
        writer.close()
    print(f'{cases} identity mutation combinations; 3 WAL snapshot checks passed')


if __name__ == '__main__':
    verify()
