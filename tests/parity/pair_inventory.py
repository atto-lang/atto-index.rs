"""Exact pair inventory for scoped declaration parity, not producer attestation."""
import itertools
import hashlib

def pair_inventory(producers, declarations, receipts):
    # Labels identify producers, not targets or authenticated artifacts.
    if (not isinstance(producers, (tuple, list)) or
            len(producers) not in (3, 4, 5, 6, 7, 8, 9) or
            any(type(p) is not str or not p or
                any(c.isspace() or not c.isprintable() for c in p) for p in producers) or
            len(set(producers)) != len(producers)):
        raise ValueError("invalid producer inventory")
    if not isinstance(declarations, dict) or set(declarations) != set(producers):
        raise ValueError("incomplete declaration inventory")
    for producer in producers:
        entry = declarations[producer]
        digest = entry.get("fact_sha256") if isinstance(entry, dict) else None
        if (type(digest) is not str or len(digest) != 64 or
                any(c not in "0123456789abcdef" for c in digest)):
            raise ValueError("invalid declaration fact digest")
    expected = list(itertools.combinations(producers, 2))
    seen = {}
    if not isinstance(receipts, (tuple, list)):
        raise ValueError("invalid pair receipt inventory")
    if len(receipts) > len(expected):
        raise ValueError("missing, duplicate or invalid pair receipt")
    for row in receipts:
        if not isinstance(row, (tuple, list)) or len(row) != 3:
            raise ValueError("missing, duplicate or invalid pair receipt")
        left, right, report_bytes = row
        if type(left) is not str or type(right) is not str:
            raise ValueError("missing, duplicate or invalid pair receipt")
        pair = (left, right)
        if pair not in expected or pair in seen or not isinstance(report_bytes, bytes) or not report_bytes:
            raise ValueError("missing, duplicate or invalid pair receipt")
        seen[pair] = {
            "left": left, "right": right,
            "left_fact_sha256": declarations[left]["fact_sha256"],
            "right_fact_sha256": declarations[right]["fact_sha256"],
            "report_sha256": hashlib.sha256(report_bytes).hexdigest(),
        }
    if set(seen) != set(expected):
        raise ValueError("incomplete pair inventory")
    return [seen[pair] for pair in expected]


def selftest():
    import unittest
    class Cases(unittest.TestCase):
        def test_subsets_and_permutations(self):
            producers = ("rs", "java", "llvm", "js")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a,b,b'report') for a,b in itertools.combinations(producers,2)]
            count = 0
            for mask in range(64):
                subset = [p for i,p in enumerate(pairs) if mask & (1<<i)]
                for permutation in itertools.permutations(subset):
                    if mask == 63:
                        self.assertEqual(pair_inventory(producers,declarations,permutation),
                                         pair_inventory(producers,declarations,pairs))
                    else:
                        with self.assertRaises(ValueError):
                            pair_inventory(producers,declarations,permutation)
                    count += 1
            self.assertEqual(count,1957)
            for bad in (pairs+[pairs[0]], [(pairs[0][1],pairs[0][0],b'report')]+pairs[1:],
                        [('rs','unknown',b'report')]+pairs[1:], [('rs','java',b'')]+pairs[1:]):
                with self.assertRaises(ValueError):
                    pair_inventory(producers,declarations,bad)
        def test_five_producer_subsets(self):
            producers = ("rs", "java", "llvm", "js", "net")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a,b,b'report') for a,b in itertools.combinations(producers,2)]
            self.assertEqual(len(pairs),10)
            full = pair_inventory(producers,declarations,pairs)
            for mask in range(1<<10):
                subset = [p for i,p in enumerate(pairs) if mask & (1<<i)]
                if mask == 1023:
                    self.assertEqual(pair_inventory(producers,declarations,subset),full)
                else:
                    with self.assertRaises(ValueError):
                        pair_inventory(producers,declarations,subset)
            for shift in range(10):
                for sequence in (pairs[shift:]+pairs[:shift], list(reversed(pairs[shift:]+pairs[:shift]))):
                    self.assertEqual(pair_inventory(producers,declarations,sequence),full)
            for i in range(10):
                bad = pairs.copy()
                a,b,report = bad[i]
                bad[i] = (b,a,report)
                with self.assertRaises(ValueError):
                    pair_inventory(producers,declarations,bad)
                with self.assertRaises(ValueError):
                    pair_inventory(producers,declarations,pairs+[pairs[i]])
            with self.assertRaises(ValueError):
                pair_inventory(producers,{k:v for k,v in declarations.items() if k!='net'},pairs)
        def test_five_producer_inventory(self):
            producers = ("rs", "java", "llvm", "js", "net")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a,b,('%s:%s' % (a,b)).encode()) for a,b in itertools.combinations(producers,2)]
            expected = pair_inventory(producers,declarations,pairs)
            self.assertEqual(len(expected),10)
            for mask in range(1024):
                subset = [p for i,p in enumerate(pairs) if mask & (1<<i)]
                if mask == 1023:
                    self.assertEqual(pair_inventory(producers,declarations,subset),expected)
                else:
                    with self.assertRaises(ValueError):
                        pair_inventory(producers,declarations,subset)
            for i,j in itertools.combinations(range(10),2):
                swapped = pairs[:]
                swapped[i],swapped[j] = swapped[j],swapped[i]
                self.assertEqual(pair_inventory(producers,declarations,swapped),expected)
            for bad in (pairs+[pairs[0]], [(pairs[0][1],pairs[0][0],b'report')]+pairs[1:],
                        [('rs','unknown',b'report')]+pairs[1:], [('rs','java',b'')]+pairs[1:]):
                with self.assertRaises(ValueError):
                    pair_inventory(producers,declarations,bad)
            for i,(left,right,raw) in enumerate(pairs):
                self.assertEqual(expected[i],{"left":left,"right":right,
                    "left_fact_sha256":declarations[left]["fact_sha256"],
                    "right_fact_sha256":declarations[right]["fact_sha256"],
                    "report_sha256":hashlib.sha256(raw).hexdigest()})
        def test_seven_producer_complete_inventory(self):
            producers = ("rs","java","llvm","js","net","cranelift","forge")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a,b,(a+":"+b).encode()) for a,b in itertools.combinations(producers,2)]
            full = pair_inventory(producers,declarations,pairs)
            self.assertEqual(len(full),21)
            # Every single missing edge, duplicate edge, reversed edge and
            # adjacent interchange is covered. Complete sets are order-independent.
            for i in range(21):
                omitted=pairs[:i]+pairs[i+1:]
                a,b,raw=pairs[i]
                for bad in (omitted,pairs+[pairs[i]],pairs[:i]+[(b,a,raw)]+pairs[i+1:],
                            pairs[:i]+[(a,b,b"")]+pairs[i+1:]):
                    with self.assertRaises(ValueError):
                        pair_inventory(producers,declarations,bad)
                rotated=pairs[i:]+pairs[:i]
                self.assertEqual(pair_inventory(producers,declarations,rotated),full)
                self.assertEqual(pair_inventory(producers,declarations,list(reversed(rotated))),full)
                self.assertEqual(full[i],{"left":a,"right":b,
                    "left_fact_sha256":declarations[a]["fact_sha256"],
                    "right_fact_sha256":declarations[b]["fact_sha256"],
                    "report_sha256":hashlib.sha256(raw).hexdigest()})
            for missing in producers:
                with self.assertRaises(ValueError):
                    pair_inventory(producers,{k:v for k,v in declarations.items() if k!=missing},pairs)
        def test_eight_producer_synthetic_inventory(self):
            # Hypothetical eighth label only; current Wasm target delegates compilation.
            # No independent producer invocation or parity claim.
            producers = ("rs", "java", "llvm", "js", "net", "cranelift", "forge", "wasm")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a, b, (a + ":" + b).encode()) for a, b in itertools.combinations(producers, 2)]
            full = pair_inventory(producers, declarations, pairs)
            self.assertEqual(len(full), 28)
            self.assertEqual(pair_inventory(producers, declarations, list(reversed(pairs))), full)
            for i, (a, b, raw) in enumerate(pairs):
                without = pairs[:i] + pairs[i+1:]
                for bad in (without, pairs + [pairs[i]], without + [(b, a, raw)],
                            without + [(a, b, b"")]):
                    with self.assertRaises(ValueError):
                        pair_inventory(producers, declarations, bad)
                changed = pairs[:]
                changed[i] = (a, b, raw + b":changed")
                changed_rows = pair_inventory(producers, declarations, changed)
                self.assertEqual([j for j in range(28) if changed_rows[j] != full[j]], [i])
                self.assertEqual(changed_rows[i]["report_sha256"], hashlib.sha256(changed[i][2]).hexdigest())
            for missing in producers:
                with self.assertRaises(ValueError):
                    pair_inventory(producers, {k: v for k, v in declarations.items() if k != missing}, pairs)
        def test_malformed_producer_labels_fail_closed(self):
            producers = ("rs", "java", "llvm")
            digest = "a" * 64
            for bad in ("", " ", "rs ", "r\ns", "r\x00s", "r\u200bs", None, 1, True, []):
                with self.assertRaisesRegex(ValueError, "^invalid producer inventory$"):
                    pair_inventory(("rs", "java", bad), {}, [])
            for bad in (None, "abc", {"rs", "java", "llvm"}, ("rs", "java", "rs")):
                with self.assertRaisesRegex(ValueError, "^invalid producer inventory$"):
                    pair_inventory(bad, {}, [])
            declarations = {p: {"fact_sha256": digest} for p in producers}
            pairs = [(a, b, b"report") for a, b in itertools.combinations(producers, 2)]
            self.assertEqual(len(pair_inventory(producers, declarations, pairs)), 3)
        def test_eight_producer_declaration_digest_binding(self):
            producers = ("rs", "java", "llvm", "js", "net", "cranelift", "forge", "wasm")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a, b, b"report") for a, b in itertools.combinations(producers, 2)]
            original = pair_inventory(producers, declarations, pairs)
            for producer in producers:
                for invalid in (None, {}, {"fact_sha256": None}, {"fact_sha256": 1},
                                {"fact_sha256": "a" * 63}, {"fact_sha256": "A" * 64},
                                {"fact_sha256": "g" * 64}, {"fact_sha256": "a" * 65}):
                    changed = dict(declarations)
                    changed[producer] = invalid
                    with self.assertRaisesRegex(ValueError, "^invalid declaration fact digest$"):
                        pair_inventory(producers, changed, pairs)
                changed = dict(declarations)
                changed[producer] = {"fact_sha256": "0" * 64}
                updated = pair_inventory(producers, changed, pairs)
                incident = [i for i, (a, b, _) in enumerate(pairs) if producer in (a, b)]
                self.assertEqual(len(incident), 7)
                self.assertEqual([i for i in range(28) if original[i] != updated[i]], incident)
                for i in range(28):
                    self.assertEqual(original[i]["report_sha256"], updated[i]["report_sha256"])
        def test_declaration_digest_mutation_subsets(self):
            # Multi-producer changes must update exactly the endpoint digests,
            # without changing the independently bound comparison reports.
            names = ("rs", "java", "llvm", "js", "net", "cranelift", "forge", "wasm", "wasmtime")
            worlds = rows = 0
            for n in range(3, 10):
                producers = names[:n]
                declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()}
                                for p in producers}
                pairs = [(a, b, (a + ":" + b).encode())
                         for a, b in itertools.combinations(producers, 2)]
                baseline = pair_inventory(producers, declarations, pairs)
                for mask in range(1 << n):
                    changed = {p: {"fact_sha256": hashlib.sha256(("changed:" + p).encode()).hexdigest()
                                   if mask & (1 << i) else declarations[p]["fact_sha256"]}
                               for i, p in enumerate(producers)}
                    actual = pair_inventory(producers, changed, list(reversed(pairs)))
                    self.assertEqual(len(actual), len(baseline))
                    for before, after in zip(baseline, actual):
                        expected = dict(before)
                        expected["left_fact_sha256"] = changed[before["left"]]["fact_sha256"]
                        expected["right_fact_sha256"] = changed[before["right"]]["fact_sha256"]
                        self.assertEqual(after, expected)
                        rows += 1
                    worlds += 1
            self.assertEqual((worlds, rows), (1016, 29688))
        def test_malformed_inventory_containers(self):
            producers = ("rs", "java", "llvm")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()}
                            for p in producers}
            pairs = [(a, b, b"report") for a, b in itertools.combinations(producers, 2)]
            for bad in (None, 7, True, "rs", list(producers), tuple(producers), set(producers)):
                with self.assertRaisesRegex(ValueError, "^incomplete declaration inventory$"):
                    pair_inventory(producers, bad, pairs)
            for bad in (None, 7, True, "receipt", {}, set(), iter(pairs)):
                with self.assertRaisesRegex(ValueError, "^invalid pair receipt inventory$"):
                    pair_inventory(producers, declarations, bad)
            for bad in (None, 7, "abc", b"abc", {}, (), ("rs", "java"),
                        ("rs", "java", b"report", 0), ([], "java", b"report"),
                        ("rs", [], b"report"), ("rs", True, b"report"),
                        ("rs", "java", bytearray(b"report"))):
                changed = [bad, *pairs[1:]]
                with self.assertRaisesRegex(ValueError, "^missing, duplicate or invalid pair receipt$"):
                    pair_inventory(producers, declarations, changed)
            self.assertEqual(pair_inventory(producers, declarations, tuple(pairs)),
                             pair_inventory(producers, declarations, [list(p) for p in pairs]))

        def test_report_digest_independence(self):
            # A mutation of one opaque comparison report changes exactly one
            # receipt digest, never its declaration endpoint digests.
            names = ("rs", "java", "llvm", "js", "net", "cranelift", "forge", "wasm", "wasmtime")
            cases = 0
            for n in range(3, 10):
                producers = names[:n]
                declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()}
                                for p in producers}
                pairs = [(a, b, (a + ":" + b).encode())
                         for a, b in itertools.combinations(producers, 2)]
                baseline = pair_inventory(producers, declarations, pairs)
                for i, (a, b, report) in enumerate(pairs):
                    changed = pairs[:]
                    new_report = report + b":changed"
                    changed[i] = (a, b, new_report)
                    actual = pair_inventory(producers, declarations, list(reversed(changed)))
                    expected = [dict(row) for row in baseline]
                    expected[i]["report_sha256"] = hashlib.sha256(new_report).hexdigest()
                    self.assertEqual(actual, expected)
                    self.assertNotEqual(actual[i], baseline[i])
                    cases += 1
            self.assertEqual(cases, 119)

        def test_same_cardinality_missing_and_duplicate_pair(self):
            # A correct pair count is insufficient: replace one required
            # edge with a duplicate of a different edge, preserving length.
            names = ("rs", "java", "llvm", "js", "net", "cranelift", "forge", "wasm", "wasmtime")
            rejected = 0
            for n in range(3, 10):
                producers = names[:n]
                declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()}
                                for p in producers}
                pairs = [(a, b, (a + ":" + b).encode())
                         for a, b in itertools.combinations(producers, 2)]
                for i, j in itertools.permutations(range(len(pairs)), 2):
                    mutated = pairs.copy()
                    mutated[i] = pairs[j]
                    with self.assertRaisesRegex(ValueError, "^missing, duplicate or invalid pair receipt$"):
                        pair_inventory(producers, declarations, mutated)
                    rejected += 1
            self.assertEqual(rejected, 2772)
        def test_nine_producer_synthetic_inventory(self):
            # Labels only: no independent Wasm/Wasmtime producer or guest claim.
            producers = ("rs", "java", "llvm", "js", "net", "cranelift", "forge", "wasm", "wasmtime")
            declarations = {p: {"fact_sha256": hashlib.sha256(p.encode()).hexdigest()} for p in producers}
            pairs = [(a, b, (a + ":" + b).encode()) for a, b in itertools.combinations(producers, 2)]
            full = pair_inventory(producers, declarations, pairs)
            self.assertEqual(len(full), 36)
            for i, (a, b, raw) in enumerate(pairs):
                without = pairs[:i] + pairs[i+1:]
                for bad in (without, pairs + [pairs[i]], without + [(b, a, raw)],
                            without + [(a, b, b"")]):
                    with self.assertRaises(ValueError):
                        pair_inventory(producers, declarations, bad)
                rotated = pairs[i:] + pairs[:i]
                self.assertEqual(pair_inventory(producers, declarations, rotated), full)
                self.assertEqual(pair_inventory(producers, declarations, list(reversed(rotated))), full)
            for p in producers:
                with self.assertRaises(ValueError):
                    pair_inventory(producers, {k: v for k, v in declarations.items() if k != p}, pairs)
            with self.assertRaisesRegex(ValueError, "^invalid producer inventory$"):
                pair_inventory(producers + ("extra",), declarations, pairs)
    result=unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Cases))
    if not result.wasSuccessful(): raise SystemExit(1)

if __name__ == "__main__": selftest()
