#!/usr/bin/env python3
"""Validate a pinned compiler-issued direct-call evidence bundle, not a manifest."""
import argparse
import hashlib
import json
import re
import sys
import unicodedata

MAX_FACTS = 16 * 1024 * 1024
MAX_BUNDLE = 128 * 1024 * 1024
MAX_SOURCE = 16 * 1024 * 1024
MAX_NODES = 4096
MAX_EDGES = 200000
SHA = re.compile(r'[0-9a-f]{64}\Z')
NAME = re.compile(r'[A-Za-z_][A-Za-z0-9_]{0,127}\Z')
FIELDS = {'schema', 'unit', 'source_sha256', 'facts_sha256', 'facts_jsonl',
          'declarations', 'direct_calls', 'dependency_complete'}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def strict_json(raw):
    def pairs(items):
        result = {}
        for k, v in items:
            require(k not in result, 'duplicate JSON key')
            result[k] = v
        return result
    def bad(value):
        raise ValueError('unsupported JSON number: ' + value)
    return json.loads(raw, object_pairs_hook=pairs, parse_constant=bad, parse_float=bad)


def canonical_unit(unit):
    return (isinstance(unit, str) and bool(unit) and ':' not in unit and '\\' not in unit
            and not any(unicodedata.category(c) in ('Cc', 'Cs') for c in unit)
            and all(p not in ('', '.', '..') for p in unit.split('/')))


def validate(bundle_bytes, source, *, expected_bundle, expected_unit, expected_compiler, expected_version):
    """Independent pins are caller supplied; trust/authentication is external."""
    require(isinstance(expected_bundle, str) and SHA.fullmatch(expected_bundle), 'bad bundle pin')
    require(canonical_unit(expected_unit), 'bad unit pin')
    require(all(isinstance(x, str) and 0 < len(x) <= 256 for x in
                (expected_compiler, expected_version)), 'bad producer pin')
    require(len(bundle_bytes) <= MAX_BUNDLE and len(source) <= MAX_SOURCE, 'input budget exceeded')
    require(digest(bundle_bytes) == expected_bundle, 'bundle digest mismatch')
    source.decode('utf-8', errors='strict')
    bundle = strict_json(bundle_bytes.decode('utf-8', errors='strict'))
    require(isinstance(bundle, dict) and set(bundle) == FIELDS, 'invalid bundle fields')
    require(bundle['schema'] == 'atto-index-dependency-evidence-v1' and
            bundle['dependency_complete'] is False, 'unsupported bundle scope')
    require(bundle['unit'] == expected_unit and bundle['source_sha256'] == digest(source),
            'source identity mismatch')
    facts = bundle['facts_jsonl']
    require(isinstance(facts, str), 'invalid fact stream')
    encoded = facts.encode('utf-8', errors='strict')
    require(len(encoded) <= MAX_FACTS and digest(encoded) == bundle['facts_sha256'], 'fact stream mismatch or budget')
    lines = facts.split('\n')
    require(len(lines) >= 3 and lines[-1] == '' and all(lines[:-1]), 'invalid JSONL framing')
    header = strict_json(lines[0])
    require(isinstance(header, dict) and all(k in header for k in
            ('kind', 'schema', 'unit', 'source_sha256', 'compiler', 'compiler_version', 'outcome', 'diagnostic')),
            'missing fact header fields')
    require(header['kind'] == 'unit' and header['schema'] == 'atto-index-facts-v1' and
            header['unit'] == expected_unit and header['source_sha256'] == digest(source) and
            header['compiler'] == expected_compiler and header['compiler_version'] == expected_version and
            header['outcome'] == 'accepted' and header['diagnostic'] is None, 'fact header identity mismatch')
    nodes = set()
    edges = set()
    owners = set()
    for line in lines[1:-1]:
        row = strict_json(line)
        require(isinstance(row, dict), 'invalid fact row')
        kind = row.get('kind')
        if kind == 'function':
            name, arity = row.get('qname'), row.get('arity')
            require(isinstance(name, str) and NAME.fullmatch(name) and type(arity) is int and
                    0 <= arity <= 4294967295, 'invalid declaration key')
            key = f'{name}/{arity}'
            require(row.get('id') == key and key not in nodes and len(nodes) < MAX_NODES and
                    row.get('owner') == 'top' and row.get('ret') in ('int', 'bool', 'void') and
                    row.get('suspends') is False and row.get('coverage') == 'full' and
                    row.get('gaps') == [] and 'rejected' in row and row['rejected'] is None,
                    'unsupported or duplicate declaration')
            nodes.add(key)
        else:
            require(kind in ('binding', 'ref', 'guard', 'flow', 'site', 'call'), 'unsupported fact kind')
            owner = row.get('fn')
            require(isinstance(owner, str) and len(owner) <= 160, 'invalid fact owner')
            owners.add(owner)
            require(len(owners) <= MAX_NODES, 'owner budget exceeded')
            if kind == 'binding':
                require(row.get('type') in ('int', 'bool') and row.get('role') in ('param', 'local'),
                        'unsupported binding')
            if kind == 'call':
                target = row.get('callee')
                require(row.get('call_kind') == 'call' and row.get('certainty') == 'EXACT' and
                        isinstance(target, str) and len(target) <= 160, 'nonexact or unsupported call')
                edges.add((owner, target))
                require(len(edges) <= MAX_EDGES, 'edge budget exceeded')
    require(bool(nodes) and owners <= nodes and all(a in nodes and b in nodes for a, b in edges),
            'unknown declaration owner or call target')
    require(bundle['declarations'] == sorted(nodes) and
            bundle['direct_calls'] == [list(edge) for edge in sorted(edges)], 'declared graph mismatch')
    return {'schema': 'atto-index-dependency-evidence-verification-v1', 'status': 'DECLARED_LOWER_BOUND_MATCH',
            'bundle_sha256': expected_bundle, 'source_sha256': digest(source), 'unit': expected_unit,
            'facts_sha256': digest(encoded), 'declarations': len(nodes), 'direct_calls': len(edges),
            'dependency_complete': False, 'manifest_eligible': False, 'can_skip_tests': False,
            'merge_eligible': False}


def read(path, limit):
    with open(path, 'rb') as stream:
        raw = stream.read(limit + 1)
    require(len(raw) <= limit, 'file budget exceeded')
    return raw


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('bundle', 'source', 'bundle-sha256', 'unit', 'compiler', 'version'):
        parser.add_argument('--' + key, required=True)
    args = parser.parse_args()
    try:
        report = validate(read(args.bundle, MAX_BUNDLE), read(args.source, MAX_SOURCE),
                          expected_bundle=args.bundle_sha256, expected_unit=args.unit,
                          expected_compiler=args.compiler, expected_version=args.version)
        print(json.dumps(report, sort_keys=True))
    except (ValueError, OSError, RecursionError) as exc:
        print(str(exc), file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
