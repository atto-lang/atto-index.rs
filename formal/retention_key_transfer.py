"""SQLite reference for two-phase function-owned unique-key replacement."""
import itertools
import sqlite3


def check(ok):
    if not ok:
        raise RuntimeError('retention key transfer mismatch')


def db_for(state):
    db = sqlite3.connect(':memory:')
    db.executescript('CREATE TABLE bindings(key TEXT PRIMARY KEY, fn TEXT NOT NULL); CREATE TABLE site_keys(key TEXT PRIMARY KEY, fn TEXT NOT NULL);')
    for table in ('bindings', 'site_keys'):
        db.executemany(f'INSERT INTO {table} VALUES (?,?)', state.items())
    db.commit()
    return db


def snapshot(db):
    return tuple(tuple(db.execute(f'SELECT key,fn FROM {table} ORDER BY key')) for table in ('bindings', 'site_keys'))


def apply(db, old, new, late_failure=False, mutant=False):
    owners = ('a', 'b', 'c')
    changed = [o for o in owners if {k for k in old if old[k] == o} != {k for k in new if new[k] == o}]
    def delete(o):
        for table in ('bindings', 'site_keys'):
            db.execute(f'DELETE FROM {table} WHERE fn=?', (o,))
    def insert(o):
        for table in ('bindings', 'site_keys'):
            db.executemany(f'INSERT INTO {table} VALUES (?,?)', [(k, v) for k, v in new.items() if v == o])
    db.execute('BEGIN IMMEDIATE')
    try:
        if mutant:
            for o in changed:
                delete(o)
                insert(o)
        else:
            for o in changed:
                delete(o)
            for o in changed:
                insert(o)
        if late_failure:
            raise ValueError('injected failure')
        db.commit()
        return True
    except (ValueError, sqlite3.IntegrityError):
        db.rollback()
        return False


states = [{k: v for k, v in zip(('x', 'y', 'z'), owners) if v is not None}
          for owners in itertools.product((None, 'a', 'b', 'c'), repeat=3)]
cases = mutations = 0
for old, new in itertools.product(states, repeat=2):
    db = db_for(old)
    before = snapshot(db)
    check(not apply(db, old, new, late_failure=True))
    check(snapshot(db) == before)
    check(apply(db, old, new))
    clean = db_for(new)
    check(snapshot(db) == snapshot(clean))
    db.close()
    clean.close()
    db = db_for(old)
    if not apply(db, old, new, mutant=True):
        check(snapshot(db) == before)
        mutations += 1
    db.close()
    cases += 1
check(cases == 4096 and mutations > 0)
print(f'{cases} clean equivalence and rollback pairs; {mutations} single-owner ordering mutation failures detected')
