"""Bounded parameter inventory and ordered signature reference model.

No compiler execution or producer completeness claim. Compare a map-based
admission model against an independent multiset/count oracle.
"""
from collections import Counter
from itertools import product, permutations


def candidate(arity, seq):
    slots = {}
    names = set()
    for i, n, t, m in seq:
        if not (0 <= i < arity) or m or t not in ("int", "bool") or n in names or i in slots:
            return None
        slots[i] = (n, t)
        names.add(n)
    if len(slots) != arity:
        return None
    return tuple(slots[i] for i in range(arity))


def oracle(arity, seq):
    if Counter(i for i, n, t, m in seq) != Counter(range(arity)):
        return None
    if len({n for i, n, t, m in seq}) != len(seq):
        return None
    if any(m or t == "String" for i, n, t, m in seq):
        return None
    return tuple((n, t) for i, n, t, m in sorted(seq))


def main():
    items = list(product(range(-1, 4), ("x", "y", "z"),
                         ("int", "bool", "String"), (False, True)))
    count = accepted = 0
    for arity in range(4):
        for length in range(4):
            alphabet = items if length <= 2 else [x for x in items if x[2] != "String" and not x[3]]
            for seq in product(alphabet, repeat=length):
                a, b = candidate(arity, seq), oracle(arity, seq)
                if a != b:
                    raise AssertionError((arity, seq, a, b))
                count += 1
                accepted += a is not None
    if (count, accepted) != (140764, 343):
        raise AssertionError((count, accepted))
    ordered = 0
    for n in range(4):
        for names in permutations("xyz", n):
            for ts in product(("int", "bool"), repeat=n):
                original = tuple(zip(names, ts))
                for perm in permutations(range(n)):
                    changed = tuple(original[i] for i in perm)
                    if (changed == original) != (perm == tuple(range(n))):
                        raise AssertionError((original, perm))
                    ordered += 1
    if ordered != 343:
        raise AssertionError(ordered)
    print(f"DECLARATION_REFERENCE_MODEL_PASS inventories={count} admitted={accepted} permutations={ordered}")


if __name__ == "__main__":
    main()
