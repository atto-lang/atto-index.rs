from itertools import product

cases = admitted = denied = mutant = 0
for n in range(1, 5):
    for parent in product(*(range(-1, i) for i in range(n))):
        for present in product((False, True), repeat=n):
            if any(present[i] and p >= 0 and not present[p] for i, p in enumerate(parent)):
                continue
            for discharged in product((False, True), repeat=n):
                if any(discharged[i] and not present[i] for i in range(n)):
                    continue
                for target in range(n):
                    direct = any(present[i] and p == target for i, p in enumerate(parent))
                    descendants = False
                    for i in range(n):
                        if not present[i]:
                            continue
                        p = parent[i]
                        while p >= 0:
                            descendants |= p == target
                            p = parent[p]
                    allowed = present[target] and discharged[target] and not direct
                    oracle = present[target] and discharged[target] and not descendants
                    assert allowed == oracle
                    cases += 1
                    admitted += allowed
                    denied += not allowed
                    mutant += (present[target] and discharged[target]) != allowed
                    if allowed:
                        after = tuple(v and i != target for i, v in enumerate(present))
                        assert all(not after[i] or p < 0 or after[p] for i, p in enumerate(parent))
assert admitted and denied and mutant
print(f'cases={cases} admitted={admitted} denied={denied} ignore_child_mutant={mutant}')
