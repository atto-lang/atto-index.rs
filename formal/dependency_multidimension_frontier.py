"""Multi-dimension SQL frontier reference; not execution of the Rust planner."""
from itertools import combinations, product
import sqlite3
from dependency_dimension_frontier import NAMES, DIMS, EDGES, BEFORE, AFTER, SCHEMA, require


def main():
    db = sqlite3.connect(":memory:")
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(SCHEMA.read_text(encoding="utf-8"))
    db.execute("CREATE TEMP TABLE replacement(id TEXT PRIMARY KEY, i TEXT, p TEXT, a TEXT)")
    db.executemany("INSERT INTO dep_declaration_v1 VALUES(?,?,?,?)", [(n, *BEFORE) for n in NAMES])
    sql = """SELECT DISTINCT d.owner FROM dep_consumed_v1 d
      JOIN replacement r ON r.id=d.target
      WHERE NOT EXISTS (SELECT 1 FROM replacement x WHERE x.id=d.owner)
        AND d.consumed_sha256 IS NOT CASE d.dimension
          WHEN 'interface' THEN r.i WHEN 'implementation' THEN r.p
          WHEN 'analysis' THEN r.a END"""
    mutants = {
        "ignore_dimension": sql.replace("CASE d.dimension\n          WHEN 'interface' THEN r.i WHEN 'implementation' THEN r.p\n          WHEN 'analysis' THEN r.a END", "r.i"),
        "include_replaced_owner": sql.replace("NOT EXISTS (SELECT 1 FROM replacement x WHERE x.id=d.owner)", "1=1"),
        "null_unsafe": sql.replace("IS NOT CASE", "<> CASE"),
    }
    # All masks on any two directed pairs, plus one fully dense graph.
    graphs = {tuple(0 for _ in EDGES), tuple(7 for _ in EDGES)}
    for x, y in combinations(range(len(EDGES)), 2):
        for a, b in product(range(8), repeat=2):
            masks = [0] * len(EDGES)
            masks[x], masks[y] = a, b
            graphs.add(tuple(masks))
    # None denotes deletion, whereas absence denotes no replacement.
    scenarios = [{}]
    for size in (1, 2):
        for selected in combinations(NAMES, size):
            for masks in product([None, *range(8)], repeat=size):
                scenarios.append(dict(zip(selected, masks)))
    scenarios.append(dict.fromkeys(NAMES, 7))
    detections = dict.fromkeys(mutants, 0)
    checked = 0
    for masks in sorted(graphs):
        edges = [(a, b, d) for (a, b), mask in zip(EDGES, masks)
                 for d in range(3) if mask & (1 << d)]
        db.execute("DELETE FROM dep_consumed_v1")
        db.executemany("INSERT INTO dep_consumed_v1 VALUES(?,?,?,?)",
                       [(a, b, DIMS[d], BEFORE[d]) for a, b, d in edges])
        for replacements in scenarios:
            db.execute("DELETE FROM replacement")
            db.executemany("INSERT INTO replacement VALUES(?,?,?,?)", [
                (n, *( (None, None, None) if mask is None else tuple(
                    AFTER[d] if mask & (1 << d) else BEFORE[d] for d in range(3))))
                for n, mask in replacements.items()])
            expected = {a for a, b, d in edges if a not in replacements and b in replacements
                        and (replacements[b] is None or replacements[b] & (1 << d))}
            observed = {row[0] for row in db.execute(sql)}
            require(observed == expected, (masks, replacements, observed, expected))
            for name, query in mutants.items():
                # Once killed, no need to re-run a mutant on every scenario.
                if not detections[name] and {row[0] for row in db.execute(query)} != expected:
                    detections[name] = 1
            checked += 1
    require((len(graphs), len(scenarios), checked) == (779, 272, 211888), "inventory")
    require(all(detections.values()), detections)
    require(db.execute("PRAGMA foreign_key_check").fetchall() == [], "foreign keys")
    db.close()
    print(f"MULTIDIMENSION_FRONTIER_SQL_PASS graphs={len(graphs)} scenarios={checked} mutants={sum(detections.values())}")


if __name__ == "__main__":
    main()
