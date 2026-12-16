"""Check canonical digest admission; caller still establishes digest provenance."""
import hashlib
import itertools
import unittest
from pair_inventory import pair_inventory


class PairDigest(unittest.TestCase):
    def test_every_profile_and_producer(self):
        malformed = [None, 1, True, b'a' * 64, '', 'a' * 63, 'a' * 65,
                     'A' * 64, 'g' * 64, 'a' * 63 + '\n', 'é' * 64,
                     '０' * 64, [], {}, '0' * 63 + '\x00']
        for n in (3, 4, 5, 6, 7, 8, 9):
            producers = tuple('p' + str(i) for i in range(n))
            valid = {p: {'fact_sha256': hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a, b, (a + ':' + b).encode()) for a, b in itertools.combinations(producers, 2)]
            result = pair_inventory(producers, valid, pairs)
            self.assertEqual(len(result), n * (n - 1) // 2)
            for p in producers:
                for bad in malformed:
                    changed = dict(valid, **{p: {'fact_sha256': bad}})
                    with self.assertRaises(ValueError):
                        pair_inventory(producers, changed, pairs)
                for bad_entry in ({}, None, [], 'x'):
                    changed = dict(valid, **{p: bad_entry})
                    with self.assertRaises(ValueError):
                        pair_inventory(producers, changed, pairs)
                for position in range(64):
                    for bad_char in ('A', 'g', ' ', '\x00', 'é'):
                        digest = 'a' * position + bad_char + 'a' * (63 - position)
                        changed = dict(valid, **{p: {'fact_sha256': digest}})
                        with self.assertRaises(ValueError):
                            pair_inventory(producers, changed, pairs)
                # Canonical digests are format checks, not provenance claims.
                for digest in ('0' * 64, 'f' * 64):
                    changed = dict(valid, **{p: {'fact_sha256': digest}})
                    for row in pair_inventory(producers, changed, pairs):
                        self.assertEqual(row['left_fact_sha256'], changed[row['left']]['fact_sha256'])
                        self.assertEqual(row['right_fact_sha256'], changed[row['right']]['fact_sha256'])


if __name__ == '__main__':
    unittest.main()
