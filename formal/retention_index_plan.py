"""Verify additive owner indexes against the actual embedded store DDL."""
import pathlib
import re
import sqlite3

root = pathlib.Path(__file__).resolve().parents[1]
source = (root / 'src/store.rs').read_text()
ddl = re.search(r'const DDL: &str = r#"(.*?)"#;', source, re.S).group(1)
indexes = (root / 'schema/function_retention_indexes_v1.sql').read_text()
tables = ('refs', 'field_refs', 'flows', 'sites', 'site_keys')


def check(ok, message):
    if not ok:
        raise AssertionError(message)


def plan(db, table):
    return ' '.join(row[3] for row in db.execute(
        f'EXPLAIN QUERY PLAN DELETE FROM {table} WHERE unit_id=? AND fn=?',
        (1, 'u::f')))


db = sqlite3.connect(':memory:', cached_statements=0)
db.execute('PRAGMA foreign_keys=ON')
db.executescript(ddl)
for table in tables:
    check('unit_id=? AND fn=?' not in plan(db, table), f'{table}: baseline unexpectedly has composite index')
db.executescript(indexes)
db.executescript(indexes)  # migration idempotence
for table in tables:
    p = plan(db, table)
    check(f'ix_{table}_unit_fn' in p and 'unit_id=? AND fn=?' in p, p)
    columns = [row[2] for row in db.execute(f'PRAGMA index_info(ix_{table}_unit_fn)')]
    check(columns == ['unit_id', 'fn'], f'{table}: wrong index key')
    # Removing the proposed index must remove the composite search plan.
    db.execute(f'DROP INDEX ix_{table}_unit_fn')
    check('unit_id=? AND fn=?' not in plan(db, table), f'{table}: missing-index control')
    db.executescript(indexes)
print(f'{len(tables)} exact-schema composite search plans; {len(tables)} missing-index controls; idempotent migration')

# Populate two units with many unrelated function owners. Exercise the same
# DELETE predicate the Rust refresh uses, including rollback and preservation.
for uid in (1, 2):
    db.execute('INSERT INTO units(id,path,sha256,compiler,compiler_version,schema,outcome,lines,generation) VALUES(?,?,?,?,?,?,?,?,?)',
               (uid, f'u{uid}', '0'*64, 'ref', '1', 'v1', 'accepted', 1, 1))
    for owner in range(256):
        fn = f'u{uid}::f{owner}'
        for j in range(4):
            key = f'{fn}/{j}'
            db.execute('INSERT INTO refs VALUES(?,?,?,?,?,?,?)', (uid,key,fn,'read',j,0,None))
            db.execute('INSERT INTO field_refs VALUES(?,?,?,?,?,?,?)', (uid,key,fn,'read',j,0,None))
            db.execute('INSERT INTO flows VALUES(?,?,?,?,?,?,?,?)', (uid,fn,key,key,'copy',j,0,None))
            db.execute('INSERT INTO sites VALUES(?,?,?,?,?)', (uid,fn,j,0,None))
            db.execute('INSERT INTO site_keys VALUES(?,?,?,?,?,?)', (uid,key,fn,j,0,None))
db.commit()

def snapshot(table):
    return db.execute(f'SELECT rowid,* FROM {table} ORDER BY rowid').fetchall()


def delete_steps(table):
    steps = 0
    def tick():
        nonlocal steps
        steps += 1
        return 0
    db.execute('BEGIN')
    db.set_progress_handler(tick, 1)
    try:
        deleted = db.execute(f'DELETE FROM {table} WHERE unit_id=? AND fn=?', (1,'u1::f128')).rowcount
    finally:
        db.set_progress_handler(None, 0)
    check(deleted == 4, f'{table}: wrong delete count')
    db.rollback()
    return steps

for table in tables:
    original = snapshot(table)
    indexed = delete_steps(table)
    db.execute(f'DROP INDEX ix_{table}_unit_fn')
    baseline = delete_steps(table)
    check(snapshot(table) == original, f'{table}: rollback changed rows')
    db.executescript(indexes)
    check(snapshot(table) == original, f'{table}: migration changed rows')
    check(indexed < baseline, f'{table}: no improvement in VM instruction count')
    print(f'{table}: {baseline} -> {indexed} VM instructions for 4-row delete')
