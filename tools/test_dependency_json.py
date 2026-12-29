"""Execute actual dependency JSON reader against independent boundary oracles."""
import json
import unittest
from dependency_json import strict_json, MAX_DEPTH


class Cases(unittest.TestCase):
    def test_all_escaped_utf16_code_units(self):
        for code in range(65536):
            raw = '"\\u%04x"' % code
            for document in (raw, '['+raw+']', '{'+raw+':0}'):
                if 0xd800 <= code <= 0xdfff:
                    with self.assertRaises(ValueError):
                        strict_json(document)
                else:
                    value = strict_json(document)
                    self.assertEqual(value, json.loads(document))

    def test_supplementary_boundaries(self):
        for high in (0xd800, 0xd801, 0xdbfe, 0xdbff):
            for low in (0xdc00, 0xdc01, 0xdffe, 0xdfff):
                raw = '"\\u%04x\\u%04x"' % (high, low)
                self.assertEqual(strict_json(raw), chr(0x10000 + ((high-0xd800)<<10) + low-0xdc00))

    def test_depth(self):
        for n in range(2*MAX_DEPTH+1):
            for document in ('['*n+'0'+']'*n, '{"x":'*n+'0'+'}'*n):
                if n <= MAX_DEPTH:
                    strict_json(document)
                else:
                    with self.assertRaises(ValueError):
                        strict_json(document)
        with self.assertRaises(ValueError):
            strict_json('['*5000+'0'+']'*5000)

    def test_bad_inputs(self):
        for raw in ('{"a":1,"\\u0061":2}', '{"x":{"a":1,"a":2}}', '1.0', '1e400', 'NaN', 'Infinity', '-Infinity', '"\\ud800x"', '{"unused":["\\udfff"]}', b'[]'):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                strict_json(raw)


if __name__ == '__main__':
    unittest.main()
