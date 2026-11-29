#!/usr/bin/env python3
"""Closed-profile candidate binding reference; trusted local reports only."""
import argparse
import hashlib
import json
import sys
from pr_snapshot import snapshot, git, oid, DIGEST
from pr_resolution import resolved_snapshot

MAX_UNITS = 10000
MAX_BLOB = 16 * 1024 * 1024
MAX_TOTAL = 128 * 1024 * 1024


def source_hashes(root, tree, size):
    raw = git(root, 'ls-tree', '-r', '-z', '--full-tree', tree)[1]
    result = {}
    total = 0
    for record in raw.split(b'\0'):
        if not record:
            continue
        meta, sep, path = record.partition(b'\t')
        if not sep:
            raise ValueError('malformed tree record')
        mode, kind, object_id = meta.split(b' ')
        if mode == b'160000' or kind == b'commit' or mode == b'120000':
            raise ValueError('closed profile rejects symlinks and gitlinks')
        if not path.endswith(b'.atto'):
            continue
        if kind != b'blob' or mode not in (b'100644', b'100755'):
            raise ValueError('unsupported source mode')
        name = path.decode('utf-8', errors='strict')
        if name in result or len(result) >= MAX_UNITS:
            raise ValueError('duplicate or excessive source units')
        obj = oid(object_id, size)
        length = int(git(root, 'cat-file', '-s', obj)[1])
        total += length
        if length > MAX_BLOB or total > MAX_TOTAL:
            raise ValueError('source size budget exceeded')
        data = git(root, 'cat-file', 'blob', obj)[1]
        if len(data) != length or data.startswith(b'version https://git-lfs.github.com/spec/v1\n'):
            raise ValueError('invalid or unresolved source blob')
        result[name] = hashlib.sha256(data).hexdigest()
    if not result:
        raise ValueError('no source units in closed profile')
    return result


def sha(value):
    return isinstance(value, str) and DIGEST.fullmatch(value) is not None


def bind(root, repo, number, base, head, static, coverage, expected, resolution=None):
    """Compare independently supplied expected identities to trusted tool reports."""
    snap = (snapshot(root, repo, number, base, head) if resolution is None else
            resolved_snapshot(root, repo, number, base, head, resolution))
    tree = snap['snapshot']['candidate_tree']
    out = dict(schema='atto-pr-binding-v1', snapshot_id=snap['snapshot_id'],
               candidate_tree=tree, static_status='UNKNOWN', coverage_status='UNKNOWN',
               merge_authorized=False, qualification='NOT_ESTABLISHED',
               resolution_commit=resolution, requires_resolution_review=resolution is not None)
    if tree is None:
        return dict(out, reason='unresolved_conflict')
    keys = {'snapshot_id', 'static_snapshot_id', 'static_manifest_sha256',
            'coverage_map_id', 'compiler_sha256', 'config_sha256', 'artifact_sha256',
            'backend', 'target'}
    if not isinstance(expected, dict) or set(expected) != keys or not all(
        sha(expected[k]) for k in keys - {'backend', 'target'}
    ) or not all(isinstance(expected[k], str) and 0 < len(expected[k]) <= 256
                 for k in ('backend', 'target')):
        return dict(out, reason='invalid_expected_identity')
    if expected['snapshot_id'] != snap['snapshot_id']:
        return dict(out, static_status='STALE', coverage_status='STALE', reason='snapshot_mismatch')
    if not isinstance(static, dict) or static.get('schema') != 'atto-pr-static-snapshot-v1':
        return dict(out, reason='missing_static_report')
    if (static.get('snapshot_id') != expected['static_snapshot_id'] or
            static.get('static_manifest_sha256') != expected['static_manifest_sha256']):
        return dict(out, static_status='STALE', reason='static_identity_mismatch')
    actual = source_hashes(root, tree, len(tree))
    declared = static.get('source_sha256_by_unit')
    if not isinstance(declared, dict) or not all(sha(v) for v in declared.values()):
        return dict(out, reason='missing_source_hashes')
    if declared != actual:
        return dict(out, static_status='STALE', reason='source_set_or_hash_mismatch')
    out.update(static_status='SOURCE_BYTES_MATCH', source_unit_count=len(actual))
    if coverage is None:
        return dict(out, coverage_status='NOT_EXECUTED', reason='no_coverage_report')
    if not isinstance(coverage, dict) or coverage.get('schema') != 'atto-pr-coverage-delta-v1':
        return dict(out, reason='invalid_coverage_report')
    fields = {'head_tree': tree, 'head_manifest': expected['static_manifest_sha256'],
              'head_map': expected['coverage_map_id'], 'compiler_sha256': expected['compiler_sha256'],
              'config_sha256': expected['config_sha256'], 'head_artifact_sha256': expected['artifact_sha256'],
              'backend': expected['backend'], 'target': expected['target']}
    if any(coverage.get(k) != v for k, v in fields.items()):
        return dict(out, coverage_status='STALE', reason='coverage_identity_mismatch')
    if coverage.get('head_has_eligible_run') is not True:
        return dict(out, coverage_status='NO_ELIGIBLE_EVIDENCE', reason='no_eligible_run_reported')
    return dict(out, coverage_status='DECLARED_IDENTITY_MATCH', reason='not_attested_or_qualified')


def load(path):
    with open(path, 'rb') as f:
        raw = f.read(MAX_TOTAL + 1)
    if len(raw) > MAX_TOTAL:
        raise ValueError('report size budget exceeded')
    def pairs(items):
        result = {}
        for k, v in items:
            if k in result:
                raise ValueError('duplicate JSON key')
            result[k] = v
        return result
    return json.loads(raw, object_pairs_hook=pairs)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('root', 'repository', 'base', 'head', 'static', 'expected'):
        p.add_argument('--' + key, required=True)
    p.add_argument('--pr', type=int, required=True)
    p.add_argument('--coverage')
    p.add_argument('--resolution-commit')
    a = p.parse_args()
    try:
        print(json.dumps(bind(a.root, a.repository, a.pr, a.base, a.head, load(a.static),
                              load(a.coverage) if a.coverage else None, load(a.expected),
                              a.resolution_commit), sort_keys=True))
    except (ValueError, OSError, UnicodeError) as e:
        print(str(e), file=sys.stderr)
        return 1
    return 0

if __name__ == '__main__':
    sys.exit(main())
