"""Plan declaration comparisons; never admit a cached receipt or skip a test.

Context digest must bind source bytes, logical unit, ordered producer profile,
comparison implementation, schema, policy and configuration. Artifact digest
must bind the complete compiler build/dependency closure, not just a launcher.
The caller must establish these identities independently before using this plan.
"""
import hashlib
import itertools
import math
import unittest


def _digest(value):
    return (type(value) is str and len(value) == 64 and
            all(c in '0123456789abcdef' for c in value))


def _validate(producers, snapshot):
    if (type(snapshot) is not dict or set(snapshot) != {'context_sha256', 'producers', 'endpoints'}
            or not _digest(snapshot['context_sha256'])):
        raise ValueError('invalid comparison context')
    profile = snapshot['producers']
    if type(profile) not in (tuple, list) or tuple(profile) != tuple(producers):
        raise ValueError('comparison profile changed')
    endpoints = snapshot['endpoints']
    if type(endpoints) is not dict or set(endpoints) != set(producers):
        raise ValueError('incomplete endpoint inventory')
    for producer in producers:
        endpoint = endpoints[producer]
        if (type(endpoint) is not dict or set(endpoint) != {'artifact_sha256', 'fact_sha256'}
                or not all(_digest(v) for v in endpoint.values())):
            raise ValueError('invalid endpoint identity')


def plan_comparisons(producers, previous, current):
    """Return ordered (recompute, unchanged_candidates) pair tuples.

    Same ordered profile only; changed profiles require a fresh inventory.
    Unchanged candidates still require receipt integrity and provenance checks.
    No receipt is read, admitted, or marked passed by this function.
    """
    if (type(producers) not in (tuple, list) or not 3 <= len(producers) <= 9
            or any(type(p) is not str or not p or
                   any(c.isspace() or not c.isprintable() for c in p) for p in producers)
            or len(set(producers)) != len(producers)):
        raise ValueError('invalid producer profile')
    _validate(producers, previous)
    _validate(producers, current)
    changed = {p for p in producers if previous['endpoints'][p] != current['endpoints'][p]}
    global_change = previous['context_sha256'] != current['context_sha256']
    recompute, candidates = [], []
    for pair in itertools.combinations(producers, 2):
        (recompute if global_change or any(p in changed for p in pair) else candidates).append(pair)
    return tuple(recompute), tuple(candidates)


def _hash(text):
    return hashlib.sha256(text.encode('utf-8')).hexdigest()


def _snapshot(producers, changed=(), field='fact_sha256', global_change=False):
    endpoints = {p: {'artifact_sha256': _hash('artifact:' + p),
                     'fact_sha256': _hash('facts:' + p)} for p in producers}
    for p in changed:
        endpoints[p][field] = _hash('different:' + field + ':' + p)
    return {'context_sha256': _hash('changed' if global_change else 'baseline'),
            'producers': list(producers), 'endpoints': endpoints}


class PlanTests(unittest.TestCase):
    def test_exhaustive_subsets(self):
        worlds = decisions = 0
        for n in range(3, 10):
            names = tuple('p' + str(i) for i in range(n))
            baseline = _snapshot(names)
            all_pairs = tuple((a, b) for i, a in enumerate(names) for b in names[i+1:])
            for mask in range(1 << n):
                changed = {p for i, p in enumerate(names) if mask & (1 << i)}
                untouched = set(names) - changed
                for context in (False, True):
                    current = _snapshot(names, changed, global_change=context)
                    recompute, candidates = plan_comparisons(names, baseline, current)
                    oracle = tuple(pair for pair in all_pairs if not context and set(pair) <= untouched)
                    self.assertEqual(candidates, oracle)
                    self.assertEqual(recompute, tuple(pair for pair in all_pairs if pair not in oracle))
                    self.assertEqual(len(recompute), math.comb(n, 2) - (0 if context else math.comb(n-len(changed), 2)))
                    worlds += 1
                    decisions += len(all_pairs)
        self.assertEqual((worlds, decisions), (2032, 59376))
        print(f'CACHE_PLAN_SUBSETS worlds={worlds} pair_decisions={decisions}')

    def test_artifact_changes_even_with_identical_facts(self):
        for n in range(3, 10):
            names = tuple('p' + str(i) for i in range(n))
            baseline = _snapshot(names)
            for p in names:
                for field in ('artifact_sha256', 'fact_sha256'):
                    stale, reusable = plan_comparisons(names, baseline, _snapshot(names, [p], field))
                    self.assertEqual(len(stale), n-1)
                    self.assertTrue(all(p in pair for pair in stale))
                    self.assertTrue(all(p not in pair for pair in reusable))

    def test_malformed_identity_rejected(self):
        names = ('rs', 'java', 'llvm')
        good = _snapshot(names)
        for bad in (None, True, 0, [], {}, 'a'*63, 'A'*64, 'g'*64, 'a'*64+'\n'):
            with self.assertRaises(ValueError):
                plan_comparisons(names, good, dict(good, context_sha256=bad))
            for p in names:
                for field in ('artifact_sha256', 'fact_sha256'):
                    snapshot = _snapshot(names)
                    snapshot['endpoints'][p][field] = bad
                    with self.assertRaises(ValueError):
                        plan_comparisons(names, snapshot, good)
                    with self.assertRaises(ValueError):
                        plan_comparisons(names, good, snapshot)
        for p in names:
            snapshot = _snapshot(names)
            del snapshot['endpoints'][p]
            with self.assertRaises(ValueError):
                plan_comparisons(names, good, snapshot)
        for profile in (None, [], list(reversed(names)), ['rs', 'java', 'foreign']):
            with self.assertRaises(ValueError):
                plan_comparisons(names, good, dict(good, producers=profile))
        snapshot = _snapshot(names)
        snapshot['endpoints']['foreign'] = snapshot['endpoints']['rs']
        with self.assertRaises(ValueError):
            plan_comparisons(names, good, snapshot)
        for profile in ((), ('rs','rs','llvm'), ('rs','java',''), ('rs','java','bad name'), ('rs','java',[])):
            with self.assertRaises(ValueError):
                plan_comparisons(profile, good, good)

    def test_output_order_and_no_mutation(self):
        names = ('z', 'a', 'b', 'q')
        before, after = _snapshot(names), _snapshot(names, ['a'])
        self.assertEqual(plan_comparisons(names, before, after),
                         ((('z','a'),('a','b'),('a','q')), (('z','b'),('z','q'),('b','q'))))
        self.assertEqual(before, _snapshot(names))
        self.assertEqual(after, _snapshot(names, ['a']))


if __name__ == '__main__':
    unittest.main()
