#!/usr/bin/env python3
"""Local candidate-impact to affected-sites handoff; trusted reports only."""
import argparse
import hashlib
import math
import json
import sys
import unicodedata
from pr_bind import source_hashes, sha, MAX_TOTAL
from pr_snapshot import snapshot, digest
from pr_resolution import resolved_snapshot

MAX_IDS = 4096
EXPECTED = {'snapshot_id', 'static_snapshot_id', 'static_manifest_sha256',
            'coverage_map_id', 'compiler_sha256', 'expected_tests'}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def identity_list(values, allow_empty):
    require(isinstance(values, list) and len(values) <= MAX_IDS and
            (allow_empty or bool(values)), 'invalid identity array size')
    for value in values:
        require(isinstance(value, str) and bool(value) and
                len(value.encode('utf-8', 'strict')) <= 512 and
                not any(unicodedata.category(c) == 'Cc' for c in value),
                'invalid identity')
    require(len(set(values)) == len(values), 'duplicate identity')
    return sorted(values)


def obj(value):
    require(isinstance(value, dict), 'expected object')
    return value


def static_snapshot_id(manifest, units):
    # Same string-only canonical object as native pr_snapshot_read (UTF-8,
    # sorted object keys). No independent authentication of the receipt.
    payload = dict(schema="atto-pr-static-snapshot-v1", manifest=manifest, units=units)
    return hashlib.sha256(json.dumps(payload, ensure_ascii=False, sort_keys=True,
                                     separators=(",", ":")).encode("utf-8")).hexdigest()


def prepare(snap, actual, analysis, expected):
    """Pure admission after independently recomputing Git snapshot and source bytes."""
    key = obj(snap['snapshot'])
    tree = key['candidate_tree']
    resolution = key.get('resolution_commit')
    require(tree is not None, 'unresolved conflict')
    require(isinstance(expected, dict) and set(expected) == EXPECTED and
            all(sha(expected[k]) for k in EXPECTED - {'expected_tests'}),
            'invalid independent identities')
    tests = identity_list(expected['expected_tests'], False)
    require(expected['snapshot_id'] == snap['snapshot_id'], 'stale Git snapshot')
    analysis = obj(analysis)
    candidate = obj(analysis.get('candidate'))
    impact = obj(analysis.get('conservative_impact'))
    require(obj(analysis.get('base')).get('commit') == key['base'] and
            obj(analysis.get('head')).get('commit') == key['head'] and
            analysis.get('merge_base') == key['merge_base'], 'stale PR ancestry')
    require(analysis.get('compiler_binary_sha256') == expected['compiler_sha256'],
            'compiler binary mismatch')
    require(analysis.get('merge_eligible') is False and
            candidate.get('merge_eligible') is False and
            candidate.get('status') == 'analyzed_declared_facts' and
            candidate.get('tree') == tree and 'resolution_commit' in candidate and
            candidate['resolution_commit'] == resolution and
            candidate.get('requires_resolution_review') is (resolution is not None) and
            candidate.get('rejected_units') == [], 'candidate not usable')
    receipt = obj(candidate.get('static_receipt'))
    require(receipt.get('schema') == 'atto-pr-static-snapshot-v1' and
            receipt.get('snapshot_id') == expected['static_snapshot_id'] and
            receipt.get('static_manifest_sha256') == expected['static_manifest_sha256'],
            'static receipt mismatch')
    sources = obj(receipt.get('source_sha256_by_unit'))
    units = obj(receipt.get('units'))
    require(bool(actual) and sources == actual and set(units) == set(actual) and
            all(sha(v) for v in units.values()), 'candidate source or fact inventory mismatch')
    require(static_snapshot_id(receipt['static_manifest_sha256'], units) == receipt['snapshot_id'],
            'static receipt fingerprint mismatch')
    require(impact.get('candidate_included') is True and impact.get('complete') is False and
            impact.get('merge_eligible') is False and
            impact.get('test_selection') == 'unknown_full_suite_required',
            'incompatible impact scope')
    affected = identity_list(impact.get('affected_functions'), True)
    seeds = identity_list(impact.get('seed_functions'), True)
    require(set(seeds).issubset(affected), 'impact omits seeds')
    for key_id in affected:
        unit, sep, symbol = key_id.partition('::')
        require(bool(sep and unit and symbol), 'unqualified affected function')
    request = dict(map_id=expected['coverage_map_id'], source_tree=tree,
                   static_manifest_sha256=expected['static_manifest_sha256'],
                   snapshot_id=expected['static_snapshot_id'],
                   affected_functions=affected, expected_tests=tests)
    return dict(schema='atto-pr-priority-handoff-v1', git_snapshot_id=snap['snapshot_id'],
                resolution_commit=resolution, request=request, request_sha256=digest(request),
                full_inventory_required=True, can_skip_tests=False, merge_eligible=False,
                scope='trusted declared candidate impact; map membership checked downstream; no execution or attestation')


def load(path):
    with open(path, 'rb') as stream:
        raw = stream.read(MAX_TOTAL + 1)
    require(len(raw) <= MAX_TOTAL, 'report size budget exceeded')
    def pairs(items):
        out = {}
        for k, v in items:
            require(k not in out, 'duplicate JSON key')
            out[k] = v
        return out
    def bad_constant(value):
        raise ValueError('nonfinite JSON constant: ' + value)
    def finite_float(value):
        result = float(value)
        require(math.isfinite(result), "nonfinite JSON number")
        return result
    return json.loads(raw, object_pairs_hook=pairs, parse_constant=bad_constant, parse_float=finite_float)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('root', 'repository', 'base', 'head', 'analysis', 'expected'):
        p.add_argument('--' + key, required=True)
    p.add_argument('--pr', type=int, required=True)
    p.add_argument('--resolution-commit')
    a = p.parse_args()
    try:
        snap = (resolved_snapshot(a.root, a.repository, a.pr, a.base, a.head, a.resolution_commit)
                if a.resolution_commit is not None else snapshot(a.root, a.repository, a.pr, a.base, a.head))
        tree = snap['snapshot']['candidate_tree']
        require(tree is not None, 'unresolved conflict')
        result = prepare(snap, source_hashes(a.root, tree, len(tree)), load(a.analysis), load(a.expected))
        print(json.dumps(result, sort_keys=True))
    except (ValueError, OSError, UnicodeError, KeyError, RecursionError) as e:
        print(str(e), file=sys.stderr)
        return 1
    return 0

if __name__ == '__main__':
    sys.exit(main())
