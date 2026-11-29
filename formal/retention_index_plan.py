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
