"""Finite admission check for six producers; no compiler or guest proof."""
import hashlib
import itertools
from pair_inventory import pair_inventory

PRODUCERS = ('rs', 'java', 'llvm', 'js', 'net', 'cranelift')
DECLARATIONS = {p: {'fact_sha256': hashlib.sha256(p.encode()).hexdigest()} for p in PRODUCERS}
PAIRS = [(a, b, (a + ':' + b).encode()) for a, b in itertools.combinations(PRODUCERS, 2)]


def check(condition, msg):
    if not condition:
        raise AssertionError(msg)


def admitted(receipts, declarations=DECLARATIONS):
    try:
        return pair_inventory(PRODUCERS, declarations, receipts)
    except ValueError:
        return None


def main():
    n = len(PAIRS)
    check(n == 15, 'wrong pair count')
    baseline = admitted(PAIRS)
    check(baseline is not None and len(baseline) == n, 'full inventory denied')
    for row, (a, b, payload) in zip(baseline, PAIRS):
        check(row == {'left': a, 'right': b, 'left_fact_sha256': DECLARATIONS[a]['fact_sha256'], 'right_fact_sha256': DECLARATIONS[b]['fact_sha256'], 'report_sha256': hashlib.sha256(payload).hexdigest()}, 'receipt binding changed')
    subset_cases = 0
    for mask in range(1 << n):
        subset = [pair for i, pair in enumerate(PAIRS) if mask & (1 << i)]
        result = admitted(subset)
        check((result == baseline) if mask == (1 << n) - 1 else result is None, 'incomplete subset admitted or full set denied')
        subset_cases += 1
    order_cases = 0
    for i in range(n):
        rotated = PAIRS[i:] + PAIRS[:i]
        for order in (rotated, list(reversed(rotated))):
            check(admitted(order) == baseline, 'receipt order changed canonical result')
            order_cases += 1
    mutation_cases = 0
    for i, (a, b, payload) in enumerate(PAIRS):
        for replacement in ((b,a,payload), (a,b,b''), (a,'foreign',payload), (a,b,'not bytes')):
            changed = PAIRS.copy()
            changed[i] = replacement
            check(admitted(changed) is None, 'invalid pair admitted')
            mutation_cases += 1
        check(admitted(PAIRS + [PAIRS[i]]) is None, 'duplicate pair admitted')
        mutation_cases += 1
        for j in range(n):
            if i == j:
                continue
            changed = PAIRS.copy()
            changed[i] = PAIRS[j]
            check(admitted(changed) is None, 'duplicate substitution admitted')
            mutation_cases += 1
    for p in PRODUCERS:
        changed = dict(DECLARATIONS)
        del changed[p]
        check(admitted(PAIRS, changed) is None, 'missing producer admitted')
        mutation_cases += 1
    print(dict(subsets=subset_cases, orderings=order_cases, malformed=mutation_cases, receipt_bindings=n))


if __name__ == '__main__':
    main()
