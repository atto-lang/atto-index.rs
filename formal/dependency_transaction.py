"""Execute the exact dependency SQL schema; not Rust manifest API execution."""
from pathlib import Path
import itertools
import sqlite3

schema = (Path(__file__).resolve().parents[1] / 'schema/dependency_manifest_v1.sql').read_text()
keys = ('a', 'b', 'c')
edges = tuple(itertools.product(keys, repeat=2))
checked = denied = 0
for mask in range(1 << len(edges)):
    graph = {edge for i, edge in enumerate(edges) if mask & (1 << i)}
    for removed in keys:
        db = sqlite3.connect(':memory:')
        db.execute('PRAGMA foreign_keys=ON')
        db.executescript(schema)
        with db:
            # Deliberately insert edges before target declarations: cycles
            # require target deferral, but the owning declaration must exist.
            for owner in keys:
                db.execute('INSERT INTO dep_declaration_v1 VALUES(?,?,?,?)', (owner, owner, owner, owner))
                db.executemany('INSERT INTO dep_consumed_v1 VALUES(?,?,?,?)',
                               [(a, b, 'interface', b) for a, b in graph if a == owner])
            db.execute('INSERT INTO dep_snapshot_v1 VALUES(1,7,?,?)', ('config','facts'))
        def snapshot():
            return (set(db.execute('SELECT rowid,* FROM dep_declaration_v1')),
                    set(db.execute('SELECT owner,target FROM dep_consumed_v1')),
                    db.execute('SELECT fact_generation FROM dep_snapshot_v1').fetchone()[0])
        before = snapshot()
        incoming = any(a != removed and b == removed for a, b in graph)
        db.execute('BEGIN IMMEDIATE')
        db.execute('DELETE FROM dep_declaration_v1 WHERE id=?', (removed,))
        db.execute('UPDATE dep_snapshot_v1 SET fact_generation=8')
        if incoming:
            try:
                db.commit()
            except sqlite3.IntegrityError:
                db.rollback()
                denied += 1
            else:
                raise AssertionError('dangling target accepted')
            assert snapshot() == before
        else:
            db.rollback()
            assert snapshot() == before
        # A valid replacement removes incoming edges and preserves unrelated
        # declaration rowids while the generation advances atomically.
        with db:
            db.execute('DELETE FROM dep_consumed_v1 WHERE target=?', (removed,))
            db.execute('DELETE FROM dep_declaration_v1 WHERE id=?', (removed,))
            db.execute('UPDATE dep_snapshot_v1 SET fact_generation=8')
        after = snapshot()
        assert after == ({row for row in before[0] if row[1] != removed},
                         {(a, b) for a, b in graph if removed not in (a, b)}, 8)
        assert db.execute('PRAGMA foreign_key_check').fetchall() == []
        checked += 1
        db.close()
print(f'{checked}/{checked} exact-schema graph/deletion transitions; {denied} dangling-target commits rejected and rolled back')
