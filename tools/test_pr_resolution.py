import hashlib
import itertools
import unittest
import test_pr_snapshot as fixtures
from pr_resolution import resolved_snapshot
from pr_bind import bind


class ResolutionTests(unittest.TestCase):
    setUp = fixtures.SnapshotTests.setUp
    git = fixtures.SnapshotTests.git
    commit = fixtures.SnapshotTests.commit
    snap = fixtures.SnapshotTests.snap
    branches = fixtures.SnapshotTests.branches

    def resolve(self, b, h, r):
        return resolved_snapshot(str(self.root), 'atto-lang/example', 1, b, h, r)

    def merge_commit(self, tree, parents, message='resolution'):
        args = ['commit-tree', tree]
        for parent in parents:
            args.extend(['-p', parent])
        return self.git(*args, '-m', message)

    def test_real_conflict_resolution_and_evidence(self):
        b, h = self.branches(True)
        self.git('checkout', '-q', 'main')
        # A manually constructed merge tree, not an assertion of correctness.
        c = self.commit('resolved.atto', 'fnc main(): int { return 42; }\n')
        tree = self.git('rev-parse', c + '^{tree}')
        r = self.merge_commit(tree, [b, h])
        s = self.resolve(b, h, r)
        self.assertEqual(s['snapshot']['candidate_tree'], tree)
        self.assertEqual(s['snapshot']['original_snapshot_id'], self.snap(b, h)['snapshot_id'])
        self.assertNotEqual(s['snapshot_id'], self.snap(b, h)['snapshot_id'])
        expected = dict(snapshot_id=s['snapshot_id'], static_snapshot_id='1'*64,
            static_manifest_sha256='2'*64, coverage_map_id='3'*64, compiler_sha256='4'*64,
            config_sha256='5'*64, artifact_sha256='6'*64, backend='rs', target='wasm32')
        static = dict(schema='atto-pr-static-snapshot-v1', snapshot_id='1'*64,
            static_manifest_sha256='2'*64, source_sha256_by_unit={'resolved.atto':
            hashlib.sha256((self.root/'resolved.atto').read_bytes()).hexdigest()})
        report = bind(str(self.root),'atto-lang/example',1,b,h,static,None,expected,r)
        self.assertEqual(report['static_status'], 'SOURCE_BYTES_MATCH')
        self.assertEqual(report['coverage_status'], 'NOT_EXECUTED')
        self.assertTrue(report['requires_resolution_review'])
        self.assertFalse(report['merge_authorized'])
        old = dict(expected, snapshot_id=self.snap(b,h)['snapshot_id'])
        self.assertEqual(bind(str(self.root),'atto-lang/example',1,b,h,static,None,old,r)['reason'],'snapshot_mismatch')

    def test_ordered_parent_sequences(self):
        b,h = self.branches(True)
        tree = self.git('rev-parse', b+'^{tree}')
        # Git commit-tree deduplicates repeated parents, so test unique sequences only.
        for n in range(4):
            for parents in itertools.permutations([self.o,b,h],n):
                r = self.merge_commit(tree,parents)
                if parents == (b,h):
                    self.assertFalse(self.resolve(b,h,r)['merge_authorized'])
                else:
                    with self.assertRaises(ValueError): self.resolve(b,h,r)

    def test_clean_override_and_exact_tree(self):
        b,h = self.branches()
        tree = self.snap(b,h)['snapshot']['candidate_tree']
        r = self.merge_commit(tree,[b,h])
        self.assertEqual(self.resolve(b,h,r)['snapshot']['candidate_tree'],tree)
        wrong = self.merge_commit(self.git('rev-parse',b+'^{tree}'),[b,h])
        with self.assertRaises(ValueError): self.resolve(b,h,wrong)

    def test_same_tree_different_resolution_and_advanced_base(self):
        b,h = self.branches(True)
        tree = self.git('rev-parse', b+'^{tree}')
        r1 = self.merge_commit(tree,[b,h],'one')
        r2 = self.merge_commit(tree,[b,h],'two')
        self.assertNotEqual(self.resolve(b,h,r1)['snapshot_id'],self.resolve(b,h,r2)['snapshot_id'])
        self.git('checkout','-q','main')
        new = self.commit('extra','new\n')
        with self.assertRaises(ValueError): self.resolve(new,h,r1)

    def test_bad_resolution_refs(self):
        b,h = self.branches(True)
        for r in ('HEAD','--help',b[:8],self.git('rev-parse',b+'^{tree}')):
            with self.assertRaises(ValueError): self.resolve(b,h,r)

if __name__ == '__main__': unittest.main()
