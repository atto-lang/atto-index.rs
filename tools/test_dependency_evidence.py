import copy
import itertools
import json
import unittest
from dependency_evidence import validate, digest

SOURCE = b'fnc a(): int { return b(); } fnc b(): int { return 42; }\n'
UNIT = 'src/日本.atto'


def pack(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()


def fixture():
    header = dict(kind='unit', schema='atto-index-facts-v1', unit=UNIT, source_sha256=digest(SOURCE),
                  compiler='atto-source.rs', compiler_version='test', outcome='accepted', diagnostic=None)
    nodes = [dict(kind='function', id=n+'/0', qname=n, arity=0, owner='top', ret='int',
                  suspends=False, coverage='full', gaps=[], rejected=None) for n in ('a', 'b')]
    call = dict(kind='call', fn='a/0', callee='b/0', call_kind='call', certainty='EXACT')
    rows = [header, nodes[0], call, nodes[1]]
    bundle = dict(schema='atto-index-dependency-evidence-v1', unit=UNIT, source_sha256=digest(SOURCE),
                  declarations=['a/0','b/0'], direct_calls=[['a/0','b/0']], dependency_complete=False)
    return bundle, rows


def seal(bundle, rows):
    facts = b'\n'.join(pack(row) for row in rows) + b'\n'
    return dict(bundle, facts_jsonl=facts.decode(), facts_sha256=digest(facts))


def admit(bundle, pin=None, source=SOURCE):
    raw = pack(bundle)
    return validate(raw, source, expected_bundle=pin or digest(raw), expected_unit=UNIT,
                    expected_compiler='atto-source.rs', expected_version='test')


class Evidence(unittest.TestCase):
    def test_mutation_subsets_even_with_resealed_bundle(self):
        # Each mutation independently violates a pinned or graph condition.
        for mask in itertools.product((False, True), repeat=10):
            bundle, rows = fixture()
            if mask[0]: bundle['unit'] = 'other.atto'
            if mask[1]: bundle['source_sha256'] = '1'*64
            if mask[2]: bundle['dependency_complete'] = True
            if mask[3]: rows[0]['compiler'] = 'atto-source.java'
            if mask[4]: rows[0]['compiler_version'] = 'other'
            if mask[5]: rows[1]['coverage'] = 'partial'
            if mask[6]: rows[2]['certainty'] = 'MAY'
            if mask[7]: bundle['direct_calls'] = []
            if mask[8]: bundle['declarations'] = ['a/0']
            if mask[9]: rows[3]['arity'] = True
            if any(mask):
                with self.assertRaises(ValueError): admit(seal(bundle, rows))
            else:
                report = admit(seal(bundle, rows))
                self.assertFalse(report['manifest_eligible'])
                self.assertFalse(report['merge_eligible'])
                self.assertFalse(report['can_skip_tests'])

    def test_all_three_node_direct_graphs(self):
        ids = ['a/0','b/0','c/0']
        pairs = list(itertools.product(ids, repeat=2))
        for mask in range(1 << len(pairs)):
            bundle, rows = fixture()
            nodes = [rows[1], rows[3], dict(rows[3], id='c/0', qname='c')]
            edges = [list(pair) for i,pair in enumerate(pairs) if mask & (1<<i)]
            calls = [dict(rows[2], fn=a, callee=b) for a,b in edges]
            bundle.update(declarations=ids, direct_calls=edges)
            report = admit(seal(bundle, [rows[0], *nodes, *calls]))
            self.assertEqual(report['direct_calls'], len(edges))
            if edges:
                wrong = dict(bundle, direct_calls=edges[1:])
                with self.assertRaises(ValueError): admit(seal(wrong, [rows[0], *nodes, *calls]))

    def test_bad_pins_and_duplicates(self):
        bundle, rows = fixture(); valid = seal(bundle, rows)
        with self.assertRaises(ValueError): admit(valid, pin='0'*64)
        with self.assertRaises(ValueError): admit(valid, source=SOURCE+b' ')
        for change in ([rows[0], rows[1], rows[1], rows[3], rows[2]],
                       [rows[0], rows[1], rows[3], dict(rows[2], callee='unknown/0')],
                       [rows[0], rows[1], rows[3], dict(rows[2], fn='unknown/0')],
                       [rows[0], rows[1], rows[3], dict(rows[2], call_kind='send')]):
            with self.assertRaises(ValueError): admit(seal(bundle, change))
        raw = pack(valid)[:-1]+b',"dependency_complete":false}'
        with self.assertRaises(ValueError):
            validate(raw, SOURCE, expected_bundle=digest(raw), expected_unit=UNIT,
                     expected_compiler='atto-source.rs', expected_version='test')
        for bad in ('NaN', 'Infinity', '1e999'):
            raw = pack(valid).replace(b'"dependency_complete":false', ('"dependency_complete":'+bad).encode())
            with self.assertRaises(ValueError):
                validate(raw, SOURCE, expected_bundle=digest(raw), expected_unit=UNIT,
                         expected_compiler='atto-source.rs', expected_version='test')

if __name__ == '__main__': unittest.main()
