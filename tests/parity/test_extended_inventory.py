"""Exercise inventory admission for six/seven producers; synthetic receipts only."""
import hashlib
import itertools
import unittest
from pair_inventory import pair_inventory


class ExtendedInventory(unittest.TestCase):
    def test_subsets_and_order(self):
        for n in (6, 7):
            producers = ('rs', 'java', 'llvm', 'js', 'net', 'forge', 'cranelift')[:n]
            declarations = {p: {'fact_sha256': hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a, b, (a + ':' + b).encode()) for a, b in itertools.combinations(producers, 2)]
            full = pair_inventory(producers, declarations, pairs)
            self.assertEqual(len(full), n * (n - 1) // 2)
            for row, (a, b, raw) in zip(full, pairs):
                self.assertEqual(row, {'left': a, 'right': b, 'left_fact_sha256': declarations[a]['fact_sha256'],
                                       'right_fact_sha256': declarations[b]['fact_sha256'],
                                       'report_sha256': hashlib.sha256(raw).hexdigest()})
            # Exhaust every subset of the first 15 pairs; keep the remaining pairs fixed.
            for mask in range(1 << 15):
                selected = [p for i, p in enumerate(pairs[:15]) if mask & (1 << i)] + pairs[15:]
                if mask == (1 << 15) - 1:
                    self.assertEqual(pair_inventory(producers, declarations, selected), full)
                else:
                    with self.assertRaises(ValueError):
                        pair_inventory(producers, declarations, selected)
            for i, (a, b, raw) in enumerate(pairs):
                for bad in (pairs[:i] + pairs[i+1:], pairs + [pairs[i]],
                            pairs[:i] + [(b, a, raw)] + pairs[i+1:]):
                    with self.assertRaises(ValueError):
                        pair_inventory(producers, declarations, bad)
            for i, j in itertools.combinations(range(len(pairs)), 2):
                changed = pairs[:]
                changed[i], changed[j] = changed[j], changed[i]
                self.assertEqual(pair_inventory(producers, declarations, changed), full)
            for p in producers:
                with self.assertRaises(ValueError):
                    pair_inventory(producers, {k: v for k, v in declarations.items() if k != p}, pairs)


if __name__ == '__main__':
    unittest.main()
