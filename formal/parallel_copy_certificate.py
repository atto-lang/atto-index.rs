"""Independent symbolic validator for a finite parallel-copy certificate.
Slots are distinct abstract locations, not physical register aliases.
A move copies the full value. Scratch starts uninitialized. No other effects.
"""
from itertools import product
from random import Random


def verify(mapping, moves):
    """Return True only if a bounded concrete schedule realizes the snapshot."""
    if type(mapping) not in (list, tuple) or not 1 <= len(mapping) <= 256:
        return False
    n = len(mapping)
    if any(type(s) is not int or not 0 <= s < n for s in mapping):
        return False
    m = sum(d != s for d, s in enumerate(mapping))
    if type(moves) not in (list, tuple) or len(moves) > 2 * m:
        return False
    # Each initial value has its own symbolic identity. -1 is not a value.
    origins = list(range(n)) + [-1]
    for pair in moves:
        if type(pair) not in (list, tuple) or len(pair) != 2:
            return False
        d, s = pair
        if (type(d) is not int or type(s) is not int or
                not 0 <= d <= n or not 0 <= s <= n or origins[s] == -1):
            return False
        origins[d] = origins[s]
    return origins[:n] == list(mapping)


def test():
    # The producer is deliberately separate from the validator. It uses
    # pending dependency counts; validation only replays concrete moves.
    def produce(mapping):
        n = len(mapping)
        p = {d: s for d, s in enumerate(mapping) if d != s}
        out = []
        while p:
            used = set(p.values())
            free = sorted(p.keys() - used)
            if free:
                d = free[0]
                out.append((d, p.pop(d)))
            else:
                if n in used:
                    raise AssertionError('scratch still live')
                d = min(p)
                out.append((n, d))
                p = {k: n if s == d else s for k, s in p.items()}
        return out

    def need(ok, message):
        if not ok:
            raise AssertionError(message)

    rng = Random(20261130)
    bounded = random_cases = corrupt = 0
    for n in range(1, 6):
        for mapping in product(range(n), repeat=n):
            moves = produce(mapping)
            need(verify(mapping, moves), (mapping, moves))
            bounded += 1
            if moves:
                need(not verify(mapping, moves[:-1]), 'truncated schedule accepted')
                corrupt += 1
    for n in (6, 8, 16, 32, 64, 128, 256):
        for _ in range(64):
            mapping = [rng.randrange(n) for _ in range(n)]
            need(verify(mapping, produce(mapping)), 'random schedule rejected')
            random_cases += 1
        cycle = list(range(1, n)) + [0]
        need(verify(cycle, produce(cycle)), 'cycle rejected')
        random_cases += 1
    negatives = [
        ([1, 0], [(0, 1), (1, 0)]),  # destructive sequential swap
        ([1, 0], [(0, 2), (1, 0)]),  # uninitialized scratch
        ([1, 0], [(2, 0), (0, 1), (1, 3)]),
        ([1, 0], [(2, 0), (0, 1), (1, -1)]),
        ([1, 0], [(2, 0), (False, 1), (1, 2)]),
        ([True, 0], [(2, 0), (0, 1), (1, 2)]),
        ([1, 0], [(2, 0), (0, 1), (1, 2), (0, 0), (1, 1)]),
        ([0], [(0, 0)]),
        ([0] * 257, []),
        ([], []),
        ([1, 0], [(2, 0), (0, 1), (1, 2, 0)]),
        ([1, 0], None),
    ]
    for mapping, moves in negatives:
        need(not verify(mapping, moves), (mapping, moves))
    print(f'COPY_CERTIFICATE bounded={bounded} larger={random_cases} truncated={corrupt} malformed={len(negatives)}')


if __name__ == '__main__':
    test()
