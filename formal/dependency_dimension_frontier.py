"""Finite SQL dimension-frontier oracle over the exact dependency schema.

Synthetic declarations and fingerprints only; not Rust planner execution,
compiler evidence, or proof of completeness of compiler-discovered edges.
"""
from hashlib import sha256
from itertools import combinations, product
from pathlib import Path
import sqlite3

NAMES = ("a", "b", "c")
DIMS = ("interface", "implementation", "analysis")
EDGES = tuple((a, b) for a in NAMES for b in NAMES if a != b)
BEFORE = tuple(sha256(f"{d}:before".encode()).hexdigest() for d in DIMS)
AFTER = tuple(sha256(f"{d}:after".encode()).hexdigest() for d in DIMS)
SCHEMA = Path(__file__).resolve().parents[1] / "schema/dependency_manifest_v1.sql"


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def main():
    db = sqlite3.connect(":memory:")
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(SCHEMA.read_text(encoding="utf-8"))
    db.execute("CREATE TEMP TABLE replacement(id TEXT PRIMARY KEY, i TEXT, p TEXT, a TEXT)")
    db.executemany("INSERT INTO dep_declaration_v1 VALUES(?,?,?,?)",
                   [(n, *BEFORE) for n in NAMES])
    scenarios = [{n: mask} for n in NAMES for mask in range(8)]
    scenarios += [{n: None} for n in NAMES]
    scenarios += [{a: 1, b: 6} for a, b in combinations(NAMES, 2)]
    sql = """
        SELECT DISTINCT d.owner FROM dep_consumed_v1 d
        JOIN replacement r ON r.id=d.target
        WHERE NOT EXISTS (SELECT 1 FROM replacement x WHERE x.id=d.owner)
          AND d.consumed_sha256 IS NOT CASE d.dimension
            WHEN 'interface' THEN r.i WHEN 'implementation' THEN r.p
            WHEN 'analysis' THEN r.a END
    """
    graphs = checked = 0
    for labels in product(range(4), repeat=len(EDGES)):
        graph = [(a, b, label - 1) for (a, b), label in zip(EDGES, labels) if label]
        db.execute("DELETE FROM dep_consumed_v1")
        db.executemany("INSERT INTO dep_consumed_v1 VALUES(?,?,?,?)",
                       [(a, b, DIMS[d], BEFORE[d]) for a, b, d in graph])
        for replacements in scenarios:
            db.execute("DELETE FROM replacement")
            rows = []
            for n, mask in replacements.items():
                values = (None, None, None) if mask is None else tuple(
                    AFTER[d] if mask & (1 << d) else BEFORE[d] for d in range(3))
                rows.append((n, *values))
            db.executemany("INSERT INTO replacement VALUES(?,?,?,?)", rows)
            expected = set()
            for owner, target, d in graph:
                if owner in replacements or target not in replacements:
                    continue
                mask = replacements[target]
                if mask is None or mask & (1 << d):
                    expected.add(owner)
            observed = {row[0] for row in db.execute(sql)}
            require(observed == expected, (labels, replacements, observed, expected))
            checked += 1
        graphs += 1
    require((graphs, checked) == (4096, 122880), (graphs, checked))
    require(db.execute("PRAGMA foreign_key_check").fetchall() == [], "foreign keys")
    db.close()
    print(f"DIMENSION_FRONTIER_SQL_PASS graphs={graphs} scenarios={checked}")


if __name__ == "__main__":
    main()
