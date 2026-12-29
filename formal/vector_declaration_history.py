"""Finite declaration history contract; independent of production Rust."""
import itertools


def require(condition):
    if not condition:
        raise RuntimeError('declaration history invariant violated')


def classify(a, b):
    if a is None:
        return 'added' if b is not None else 'absent'
    if b is None:
        return 'removed'
    return 'unchanged_projection' if a == b else 'changed_projection'


def main():
    states = list(itertools.product((None, 0, 1), repeat=3))
    comparisons = 0
    admitted = 0
    contradictory = 0
    mutation_witnesses = 0
    reverse = {'added': 'removed', 'removed': 'added', 'absent': 'absent',
               'unchanged_projection': 'unchanged_projection', 'changed_projection': 'changed_projection'}
    for a, b, direct, producer, same_source in itertools.product(states, states, (False, True), (False, True), (False, True)):
        actual = direct and producer and (not same_source or a == b)
        expected = not (not direct or not producer or (same_source and a != b))
        require(actual == expected)
        comparisons += 1
        if direct and producer and same_source and a != b:
            contradictory += 1
        if direct and producer and not actual:
            mutation_witnesses += 1
        if actual:
            admitted += 1
            rows = [(i, classify(x, y)) for i, (x, y) in enumerate(zip(a, b)) if x is not None or y is not None]
            require([i for i, _ in rows] == [i for i in range(3) if a[i] is not None or b[i] is not None])
            require(all(reverse[k] == classify(b[i], a[i]) for i, k in rows))
            require(all(k == 'unchanged_projection' for _, k in rows) if same_source else True)
    require((comparisons, admitted, contradictory, mutation_witnesses) == (5832, 756, 702, 702))
    print(f'{comparisons} comparisons, {admitted} admitted, {contradictory} equal-source contradictions, {mutation_witnesses} weaker-rule witnesses')


if __name__ == '__main__':
    main()
