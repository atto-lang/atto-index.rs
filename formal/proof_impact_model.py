"""Exact recursive SQL vs independent graph closure; synthetic receipts, not Rust."""
from itertools import product
from pathlib import Path
import sqlite3

ROOT = Path(__file__).resolve().parent.parent
DDL = (ROOT / 'schema/proof_receipts_v1.sql').read_text()
QUERY = (ROOT / 'schema/proof_impact_v1.sql').read_text()


def need(ok):
    if not ok:
        raise AssertionError('proof impact mismatch')


def ident(n):
    return f'{n:064x}'


def impact(db, name):
    return [row[0] for row in db.execute(QUERY, (name,))]


def main():
    db = sqlite3.connect(':memory:')
    db.execute('PRAGMA foreign_keys=ON')
    db.executescript(DDL)
    # Distinct claims allow each synthetic owner to name each target once.
    nodes = range(1, 4)
    edges = list(product(nodes, repeat=2))
    db.executemany('INSERT INTO proof_receipts_v1 VALUES (?,?,?)',
                   [(ident(i), f'c{i}', 'UNSAT') for i in nodes])
    count = 0
    for graph in range(1 << len(edges)):
        links = [(a, b) for bit, (a, b) in enumerate(edges) if graph & (1 << bit)]
        for mask in range(8):
            seeds = {i for i in nodes if mask & (1 << (i-1))}
            db.execute('DELETE FROM proof_receipt_inputs_v1')
            rows = [(ident(a), f'receipt:c{b}', ident(b)) for a, b in links]
            rows += [(ident(a), 'source', ident(0)) for a in seeds]
            # Same digest under an ordinary input name is NOT a proof edge.
            rows += [(ident(a), 'ordinary', ident(1)) for a in nodes]
            db.executemany('INSERT INTO proof_receipt_inputs_v1 VALUES (?,?,?)', rows)
            expected = set(seeds)
            while True:
                next_set = expected | {a for a, b in links if b in expected}
                if next_set == expected:
                    break
                expected = next_set
            need(impact(db, 'source') == sorted(map(ident, expected)))
            count += 1
    need(count == 4096)
    db.execute('DELETE FROM proof_receipt_inputs_v1')
    # Two historical versions of a claim; only the referenced digest propagates.
    db.execute('INSERT INTO proof_receipts_v1 VALUES (?,?,?)', (ident(4), 'c1', 'SAT'))
    db.executemany('INSERT INTO proof_receipt_inputs_v1 VALUES (?,?,?)', [
        (ident(1), 'source', ident(0)),
        (ident(2), 'receipt:c1', ident(4)),
        (ident(3), 'ordinary', ident(1)),
    ])
    need(impact(db, 'source') == [ident(1)])
    db.execute('UPDATE proof_receipt_inputs_v1 SET digest=? WHERE receipt_id=? AND name=?',
               (ident(1), ident(2), 'receipt:c1'))
    need(impact(db, 'source') == [ident(1), ident(2)])
    # The SQL returns a sentinel extra row, allowing native callers to reject
    # rather than silently truncate. Exercise exact boundary and excess.
    db.execute('DELETE FROM proof_receipt_inputs_v1')
    db.execute('DELETE FROM proof_receipts_v1')
    db.executemany('INSERT INTO proof_receipts_v1 VALUES (?,?,?)',
                   [(ident(i), f'c{i}', 'UNKNOWN') for i in range(1, 1027)])
    db.executemany('INSERT INTO proof_receipt_inputs_v1 VALUES (?,?,?)',
                   [(ident(i), 'source', ident(0)) for i in range(1, 1025)])
    need(len(impact(db, 'source')) == 1024)
    db.execute('INSERT INTO proof_receipt_inputs_v1 VALUES (?,?,?)', (ident(1025), 'source', ident(0)))
    need(len(impact(db, 'source')) == 1025)
    db.execute('INSERT INTO proof_receipt_inputs_v1 VALUES (?,?,?)', (ident(1026), 'source', ident(0)))
    need(len(impact(db, 'source')) == 1025)
    db.close()
    print(f'PROOF_IMPACT_SQL_ONLY worlds={count} historical_controls=2 budget_controls=3 sqlite={sqlite3.sqlite_version}')


if __name__ == '__main__':
    main()
