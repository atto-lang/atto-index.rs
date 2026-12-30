"""Finite dimension-aware frontier refinement; not execution of the Rust planner.

Two declarations, three independent fingerprint dimensions, all directed
edge subsets including cycles/self-edges, each declaration unedited, deleted,
or reanalyzed with any changed-dimension subset. The reference reconstructs
final fingerprints independently and tests retained dependency receipts.
"""
from itertools import product

KEYS = range(2)
DIMS = range(3)
EDGES = tuple(product(KEYS, KEYS, DIMS))
# -2 = unchanged/unreviewed, -1 = deleted, 0..7 = reanalyzed dimension mask.
OPTIONS = range(-2, 8)


def frontier(edges, replacement, mutant=None):
    pending = set()
    for owner, target, dimension in edges:
        if replacement[owner] != -2 and mutant != 'reschedule_reviewed':
            continue
        change = replacement[target]
        if change == -1:
            if mutant != 'ignore_delete':
                pending.add(owner)
        elif change >= 0:
            if mutant == 'any_dimension':
                if change:
                    pending.add(owner)
            elif change & (1 << dimension):
                pending.add(owner)
    return pending


def reference(edges, replacement):
    old = {k: tuple((k, d, 0) for d in DIMS) for k in KEYS}
    final = {}
    for k in KEYS:
        choice = replacement[k]
        if choice != -1:
            final[k] = tuple((k, d, 0 if choice < 0 else (choice >> d) & 1) for d in DIMS)
    # For every retained, unreviewed owner, the entire old receipt row is
    # reusable iff the referenced final fingerprint still exists and equals it.
    return {owner for owner in KEYS if replacement[owner] == -2 and any(
        target not in final or old[target][d] != final[target][d]
        for o, target, d in edges if o == owner)}


def main():
    checks = 0
    killed = set()
    for mask in range(1 << len(EDGES)):
        graph = tuple(e for i, e in enumerate(EDGES) if mask & (1 << i))
        for replacement in product(OPTIONS, repeat=2):
            expected = reference(graph, replacement)
            actual = frontier(graph, replacement)
            if actual != expected:
                raise AssertionError((graph, replacement, expected, actual))
            for mutant in ('reschedule_reviewed', 'ignore_delete', 'any_dimension'):
                if mutant not in killed and frontier(graph, replacement, mutant) != expected:
                    killed.add(mutant)
            checks += 1
    if checks != 409600:
        raise AssertionError(f"incomplete enumeration: {checks}")
    if killed != {'reschedule_reviewed', 'ignore_delete', 'any_dimension'}:
        raise AssertionError(f"missing mutant controls: {killed}")
    print(f'{checks}/{checks} finite dimension-frontier comparisons; {len(killed)}/3 mutant controls detected')


if __name__ == '__main__':
    main()
