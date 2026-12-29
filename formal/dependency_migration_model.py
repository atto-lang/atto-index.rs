"""Actual SQLite migration statements, not execution of the Rust opener."""
from pathlib import Path
import hashlib
import itertools
import sqlite3

root = Path(__file__).resolve().parents[1]
schema = (root / 'schema/dependency_manifest_v1.sql').read_text()
reset = (root / 'schema/dependency_manifest_rebind_v1.sql').read_text()
legacy = schema.replace('config_sha256 TEXT NOT NULL,\n  facts_sha256 TEXT NOT NULL', 'config_sha256 TEXT NOT NULL')
blob = hashlib.sha1(b'blob ' + str(len(legacy.encode())).encode() + b'\0' + legacy.encode()).hexdigest()
if blob != '62e7451df552f4490204d6f4aca05ba7de48b6a0':
    raise RuntimeError('legacy schema fixture changed')


def require(condition):
    if not condition:
        raise AssertionError('migration invariant failed')


def statements(db, script):
    # executescript would implicitly commit in Python; mirror Rust execute_batch.
    stmt = ''
    for line in script.splitlines(keepends=True):
        stmt += line
        if sqlite3.complete_statement(stmt):
            db.execute(stmt)
            stmt = ''
    require(not stmt.strip())


def columns(db):
    return tuple(r[1] for r in db.execute('PRAGMA table_info(dep_snapshot_v1)'))


def snapshot(db):
    return (tuple(db.execute('SELECT rowid,* FROM dep_snapshot_v1')),
            tuple(db.execute('SELECT rowid,* FROM dep_declaration_v1 ORDER BY id')),
            tuple(db.execute('SELECT rowid,* FROM dep_consumed_v1 ORDER BY owner,target,dimension')),
            tuple(db.execute('SELECT rowid,* FROM static_facts')),
            tuple(db.execute('SELECT * FROM meta')))


def migrate(db, fail=False):
    db.execute('BEGIN IMMEDIATE')
    try:
        cols = columns(db)
        if cols == ('singleton', 'fact_generation', 'config_sha256'):
            statements(db, reset)
        elif cols not in ((), ('singleton', 'fact_generation', 'config_sha256', 'facts_sha256')):
            raise ValueError('unexpected dependency snapshot schema')
        statements(db, schema)
        if fail:
            raise ValueError('injected failure after DDL')
        db.commit()
    except BaseException:
        db.rollback()
        raise


keys = 'abc'
edges = list(itertools.product(keys, repeat=2))
for mask in range(512):
    db = sqlite3.connect(':memory:')
    db.execute('PRAGMA foreign_keys=ON')
    db.executescript(legacy + 'CREATE TABLE static_facts(id TEXT); CREATE TABLE meta(k TEXT,v TEXT);')
    db.execute("INSERT INTO static_facts VALUES('checked-fact')")
    db.execute("INSERT INTO meta VALUES('generation','7')")
    db.execute("INSERT INTO dep_snapshot_v1 VALUES(1,7,'legacy-config')")
    db.executemany('INSERT INTO dep_declaration_v1 VALUES(?,?,?,?)', [(k,k,k,k) for k in keys])
    db.executemany('INSERT INTO dep_consumed_v1 VALUES(?,?,?,?)', [(a,b,'interface',b) for i,(a,b) in enumerate(edges) if mask & (1<<i)])
    db.commit()
    before = snapshot(db)
    try:
        migrate(db, fail=True)
    except ValueError:
        pass
    else:
        raise AssertionError('injected failure not delivered')
    require(snapshot(db) == before and len(columns(db)) == 3)
    migrate(db)
    require(snapshot(db) == ((), (), (), before[3], before[4]))
    require(len(columns(db)) == 4 and not list(db.execute('PRAGMA foreign_key_check')))
    # A subsequent migration must preserve a newly bound snapshot.
    db.execute("INSERT INTO dep_snapshot_v1 VALUES(1,7,'new-config','exact-facts')")
    db.execute("INSERT INTO dep_declaration_v1 VALUES('new','i','b','a')")
    db.commit()
    bound = snapshot(db)
    migrate(db)
    require(snapshot(db) == bound)
    db.close()

# Fresh database initialization and unsupported layout rejection.
db = sqlite3.connect(':memory:')
migrate(db)
require(len(columns(db)) == 4)
db.close()
db = sqlite3.connect(':memory:')
db.execute('CREATE TABLE dep_snapshot_v1 (wrong TEXT)')
try:
    migrate(db)
except ValueError:
    pass
else:
    raise AssertionError('unknown schema accepted')
require(columns(db) == ('wrong',))
print('512 legacy graphs: 512 rollback, 512 rebind and 512 idempotence cases; 2 schema controls passed')
