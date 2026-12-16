"""Check planned declaration coverage, not execution or producer provenance."""
import hashlib
import itertools
import unittest
from triad import FIXTURE_SHA256, plan


class ProfilePlan(unittest.TestCase):
    def test_explicit_profiles(self):
        profiles = [
            ((False,False,False,False), ('rs','java','llvm'), ('scalar_order','scalar_chain','scalar_order_multiline'), 9),
            ((True,False,False,False), ('rs','java','llvm','js'), ('scalar_chain','int_order'), 12),
            ((True,True,False,False), ('rs','java','llvm','js','net'), ('main_literal','main_arithmetic'), 20),
            ((True,True,False,True), ('rs','java','llvm','js','net','cranelift'), ('main_literal','main_arithmetic'), 30),
            ((True,True,True,True), ('rs','java','llvm','js','net','cranelift','forge'), ('scalar_chain','int_order','main_precedence','main_arithmetic'), 84),
        ]
        seen = set()
        for args, expected_producers, expected_cases, pair_count in profiles:
            producers, fixtures = plan(*args)
            self.assertEqual(producers, expected_producers)
            self.assertEqual(tuple(f[0] for f in fixtures), expected_cases)
            self.assertEqual(len(list(itertools.combinations(producers,2)))*len(fixtures), pair_count)
            for name, source, declarations in fixtures:
                self.assertEqual(hashlib.sha256(source).hexdigest(), FIXTURE_SHA256[name])
                self.assertTrue(declarations)
                seen.add(name)
        self.assertEqual(seen, set(FIXTURE_SHA256))

    def test_invalid_dependencies(self):
        for args in [(False,True,False,False),(True,False,False,True),(False,True,False,True),
                     (False,True,True,True),(True,False,True,True),(False,False,True,False)]:
            with self.assertRaises(RuntimeError):
                plan(*args)


if __name__ == '__main__':
    unittest.main()
