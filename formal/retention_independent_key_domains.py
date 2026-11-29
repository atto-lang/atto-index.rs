"""Finite SQLite reference for independent binding and site key inventories.
Synthetic schema; does not execute the Rust ingestion implementation.
"""
import itertools
import sqlite3

TABLES = ('bindings', 'site_keys')
OWNERS = ('a', 'b')
KEYS = ('x', 'y')


def need(ok, message):
    if not ok:
        raise AssertionError(message)


def snapshot(db):
    return tuple(tuple(db.execute(f'SELECT key,fn FROM {t} ORDER BY key')) for t in TABLES)


def changed_owners(old, new):
    return tuple(o for o in OWNERS if any(
        {k for k, owner in before if owner == o} != {k for k, owner in after if owner == o}
        for before, after in zip(old, new)))


def apply(db, old, new, fail=False, mutant=False):
    changed = changed_owners(old, new)
    if mutant:
        # Incorrectly compute retention from binding keys alone.
        changed = changed_owners((old[0],), (new[0],))
    db.execute('BEGIN IMMEDIATE')
    try:
        for owner in changed:
            for table in TABLES:
                db.execute(f'DELETE FROM {table} WHERE fn=?', (owner,))
        for owner in changed:
            for table, rows in zip(TABLES, new):
                db.executemany(f'INSERT INTO {table} VALUES (?,?)',
                               [(k, o) for k, o in rows if o == owner])
        if fail:
            raise ValueError('late rollback control')
        db.commit()
        return True
    except (ValueError, sqlite3.IntegrityError):
        db.rollback()
        return False


def main():
    inventories = [tuple((k, o) for k, o in zip(KEYS, values) if o is not None)
                   for values in itertools.product((None, *OWNERS), repeat=len(KEYS))]
    states = tuple(itertools.product(inventories, repeat=len(TABLES)))
    cases = controls = mutants = 0
    db = sqlite3.connect(':memory:', isolation_level=None)
    for table in TABLES:
        db.execute(f'CREATE TABLE {table}(key TEXT PRIMARY KEY, fn TEXT NOT NULL)')
    def reset(state):
        for table, rows in zip(TABLES, state):
            db.execute(f'DELETE FROM {table}')
            db.executemany(f'INSERT INTO {table} VALUES (?,?)', rows)
    for old, new in itertools.product(states, repeat=2):
        reset(old)
        unchanged = set(OWNERS) - set(changed_owners(old, new))
        # A trigger makes rewriting any retained owner observably invalid,
        # even if SQLite happens to reuse its original row IDs.
        for table in TABLES:
            for owner in unchanged:
                db.execute(f"CREATE TRIGGER guard_{table}_{owner} BEFORE DELETE ON {table} WHEN OLD.fn='{owner}' BEGIN SELECT RAISE(ABORT,'retained owner rewritten'); END")
        need(not apply(db, old, new, fail=True), 'late failure admitted')
        need(snapshot(db) == old, 'rollback changed inventory')
        need(apply(db, old, new), 'valid transition rejected')
        need(snapshot(db) == new, 'incremental/clean mismatch')
        for table in TABLES:
            for owner in unchanged:
                db.execute(f'DROP TRIGGER guard_{table}_{owner}')
        reset(old)
        result = apply(db, old, new, mutant=True)
        if not result or snapshot(db) != new:
            mutants += 1
        if old[0] == new[0] and old[1] != new[1]:
            need(not result or snapshot(db) != new, 'site-only mutation escaped')
            controls += 1
        cases += 1
    db.close()
    need(cases == 6561 and controls == 648 and mutants > 0, 'incomplete enumeration')
    print(f'KEY_DOMAINS pairs={cases} rollback={cases} site_only={controls} mutation_witnesses={mutants} sqlite={sqlite3.sqlite_version}')


if __name__ == '__main__':
    main()
