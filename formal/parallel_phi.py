"""Emit SMT obligations for all three-slot parallel-copy maps.
Each slot is an arbitrary signed-i64 bit pattern. This models only the
reference move scheduler, not any compiler backend or exception path.
"""
from itertools import product


def schedule(mapping):
    pending = {dst: src for dst, src in enumerate(mapping) if dst != src}
    moves = []
    while pending:
        # A destination that is no longer needed as a source can be overwritten.
        free = next((dst for dst in sorted(pending) if dst not in pending.values()), None)
        if free is not None:
            moves.append((free, pending.pop(free)))
        else:
            # Break a cycle by saving the old destination in scratch slot 3.
            dst = min(pending)
            moves.append((3, dst))
            pending = {d: (3 if s == dst else s) for d, s in pending.items()}
    return moves


def symbolic_state(moves):
    slots = ['a', 'b', 'c', 'scratch']
    for dst, src in moves:
        slots[dst] = slots[src]
    return slots[:3]


def emit():
    print('(set-logic QF_BV)')
    print('(set-option :timeout 10000)')
    for name in ('a', 'b', 'c', 'scratch'):
        print(f'(declare-const {name} (_ BitVec 64))')
    labels = ('a', 'b', 'c')
    for mapping in product(range(3), repeat=3):
        name = ''.join(map(str, mapping))
        moves = schedule(mapping)
        if len(moves) > 4:
            raise AssertionError('unexpected move budget')
        actual = symbolic_state(moves)
        expected = [labels[i] for i in mapping]
        diffs = ' '.join(f'(distinct {a} {b})' for a, b in zip(actual, expected))
        print(f'(echo "parallel_{name}")')
        print(f'(push) (assert (or {diffs})) (check-sat) (pop)')
    # Nonvacuity and regression controls: sequential overwrite and incorrect
    # predecessor association must admit a difference from the snapshot.
    for mapping in ((1, 0, 2), (1, 2, 0), (2, 0, 1), (1, 1, 0)):
        actual = symbolic_state(list(enumerate(mapping)))
        expected = [labels[i] for i in mapping]
        diffs = ' '.join(f'(distinct {a} {b})' for a, b in zip(actual, expected))
        print(f'(echo "mutant_sequential_{"".join(map(str, mapping))}")')
        print(f'(push) (assert (or {diffs})) (check-sat) (pop)')
    print('(declare-const edge Bool)')
    print('(echo "mutant_wrong_predecessor")')
    print('(push) (assert (distinct (ite edge a b) (ite edge b a))) (check-sat) (pop)')


if __name__ == '__main__':
    emit()
