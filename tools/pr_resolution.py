"""Explicit resolution candidate: exact ordered parents, never merge authorization."""
from pr_snapshot import snapshot, git, oid, digest, paths, HEX


def resolved_snapshot(root, repo, number, base, head, resolution):
    original = snapshot(root, repo, number, base, head)
    key = original['snapshot']
    size = len(base)
    if not isinstance(resolution, str) or len(resolution) != size or not HEX.fullmatch(resolution):
        raise ValueError('full resolution commit OID required')
    if git(root, 'cat-file', '-t', resolution)[1].strip() != b'commit':
        raise ValueError('resolution must be a commit')
    raw = git(root, 'cat-file', 'commit', resolution)[1]
    header, sep, _ = raw.partition(b'\n\n')
    if not sep:
        raise ValueError('invalid resolution commit header')
    trees = [oid(line[5:], size) for line in header.splitlines() if line.startswith(b'tree ')]
    parents = [oid(line[7:], size) for line in header.splitlines() if line.startswith(b'parent ')]
    if len(trees) != 1 or base == head or parents != [base, head]:
        raise ValueError('resolution must have exactly the ordered base and head parents')
    tree = trees[0]
    if git(root, 'cat-file', '-t', tree)[1].strip() != b'tree':
        raise ValueError('resolution tree missing or invalid')
    if key['state'] == 'clean' and tree != key['candidate_tree']:
        raise ValueError('clean merge override is outside resolution profile')
    resolved = dict(key, schema='atto-pr-resolution-v1', state='submitted_candidate',
                    candidate_tree=tree, original_snapshot_id=original['snapshot_id'],
                    resolution_commit=resolution)
    return dict(original, snapshot=resolved, snapshot_id=digest(resolved),
                candidate_changes=paths(root, base, tree),
                candidate_changes_from_head=paths(root, head, tree),
                requires_resolution_review=True, merge_authorized=False)
