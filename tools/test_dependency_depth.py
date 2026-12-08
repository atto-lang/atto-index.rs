"""Pre-decoder depth guard: independent valid JSON boundary oracle."""
import itertools
import json
import unittest
from unittest.mock import patch
from dependency_json import MAX_DEPTH, strict_json


class DepthCases(unittest.TestCase):
    def test_decoder_not_called(self):
        for document in ('[' * 5000 + ']' * 5000,
                         '{"x":' * 5000 + '0' + '}' * 5000):
            with patch('dependency_json.json.loads', side_effect=AssertionError('decoder entered')):
                with self.assertRaisesRegex(ValueError, 'before decoding'):
                    strict_json(document)

    def test_mixed_boundaries(self):
        for prefix in itertools.product('ao', repeat=8):
            for n in (MAX_DEPTH - 1, MAX_DEPTH, MAX_DEPTH + 1, MAX_DEPTH + 2):
                for leaf in (0, [], {}, '"\\[{}]'):
                    value = leaf
                    for kind in reversed((prefix * 9)[:n]):
                        value = [value] if kind == 'a' else {'x': value}
                    document = json.dumps(value)
                    if n <= MAX_DEPTH:
                        self.assertEqual(strict_json(document), value)
                    else:
                        with self.assertRaises(ValueError):
                            strict_json(document)

    def test_quoted_tokens(self):
        for n in range(12):
            for char in ('"', '\\', '[', ']', '{', '}', '\n'):
                value = {'x' + '\\' * n + char: '\\' * n + char + '[{}]' * 100}
                self.assertEqual(strict_json(json.dumps(value)), value)


if __name__ == '__main__':
    unittest.main()
