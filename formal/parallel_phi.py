"""SMT obligations for every 3-, 4-, and 5-slot parallel-copy mapping.
Reference scheduler only; no production backend or exception-path claim.
"""
from itertools import product


def need(ok, message):
    if not ok:
        raise AssertionError(message)


def schedule(mapping):
    n = len(mapping)
    pending = {d: s for d, s in enumerate(mapping) if d != s}
    origins = list(range(n + 1))
    moves = []

    def invariant():
        need(all(origins[s] == mapping[d] for d, s in pending.items()), 'pending source lost')
        need(all(origins[d] == mapping[d] for d in range(n) if d not in pending), 'completed destination changed')

    def move(d, s):
        moves.append((d, s))
        origins[d] = origins[s]

    invariant()
    while pending:
        free = next((d for d in sorted(pending) if d not in pending.values()), None)
        if free is not None:
            move(free, pending.pop(free))
        else:
            need(n not in pending.values(), 'live scratch overwritten')
            d = min(pending)
            move(n, d)
            pending = {k: (n if s == d else s) for k, s in pending.items()}
        invariant()
        need(len(moves) <= n + n // 2, 'move budget exceeded')
    return moves


def symbolic_state(n, moves):
    slots = [f'v{i}' for i in range(n)] + ['scratch']
    for d, s in moves:
        slots[d] = slots[s]
    return slots[:n]


def obligation(mapping, moves, label):
    actual = symbolic_state(len(mapping), moves)
    expected = [f'v{i}' for i in mapping]
    diffs = ' '.join(f'(distinct {a} {b})' for a, b in zip(actual, expected))
    print(f'(echo "{label}")')
    print(f'(push) (assert (or {diffs})) (check-sat) (pop)')


def emit():
    print('(set-logic QF_BV)')
    print('(set-option :timeout 10000)')
    for name in [f'v{i}' for i in range(5)] + ['scratch']:
        print(f'(declare-const {name} (_ BitVec 64))')
    for n in (3, 4, 5):
        for mapping in product(range(n), repeat=n):
            label = f'parallel_{n}_' + ''.join(map(str, mapping))
            obligation(mapping, schedule(mapping), label)
    for mapping in ((1, 0, 2), (1, 2, 0), (2, 0, 1), (1, 1, 0), (1, 0, 3, 2), (1, 2, 3, 4, 0)):
        label = 'mutant_sequential_' + ''.join(map(str, mapping))
        obligation(mapping, list(enumerate(mapping)), label)
    print('(declare-const edge Bool)')
    print('(echo "mutant_wrong_predecessor")')
    print('(push) (assert (distinct (ite edge v0 v1) (ite edge v1 v0))) (check-sat) (pop)')


if __name__ == '__main__':
    emit()
