import itertools
import os
import pathlib
import subprocess
import tempfile
import unittest
from pr_snapshot import snapshot, match_evidence, parse_merge_tree, digest


class SnapshotTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.email', 'test@example.invalid')
        self.git('config', 'user.name', 'fixture')
        self.o = self.commit('shared', 'original\n')

    def git(self, *args):
        return subprocess.check_output(['git', '-C', str(self.root), *args], stderr=subprocess.PIPE).decode().strip()

    def commit(self, path, data):
        (self.root / path).write_text(data)
        self.git('add', '--', path)
        self.git('commit', '-qm', 'fixture')
        return self.git('rev-parse', 'HEAD')

    def snap(self, b, h):
        return snapshot(str(self.root), 'atto-lang/example', 1, b, h)

    def branches(self, conflict=False):
        b = self.commit('shared' if conflict else 'base', 'base\n')
        self.git('checkout', '-qb', 'topic', self.o)
        h = self.commit('shared' if conflict else 'head', 'head\n')
        return b, h

    def test_clean_exact_tree_and_no_mutation(self):
        b, h = self.branches()
        s = self.snap(b, h)
        self.assertEqual(s['snapshot']['merge_base'], self.o)
        self.assertEqual(s['candidate_changes'], ['head'.encode().hex()])
        self.assertEqual(self.git('rev-parse', 'HEAD'), h)
        self.assertEqual(self.git('status', '--porcelain'), '')
        self.git('merge', '--no-edit', b)
        self.assertEqual(s['snapshot']['candidate_tree'], self.git('rev-parse', 'HEAD^{tree}'))
        self.assertFalse(s['merge_authorized'])

    def test_conflict_never_candidate(self):
        b, h = self.branches(True)
        s = self.snap(b, h)
        self.assertEqual(s['snapshot']['state'], 'conflicted')
        self.assertIsNone(s['snapshot']['candidate_tree'])
        self.assertIsNone(s['candidate_changes'])
        self.assertEqual(s['semantic_status'], 'UNKNOWN')
        stages = s['conflict_stages']
        self.assertEqual([r['stage'] for r in stages], [1, 2, 3])
        for r, commit in zip(stages, (self.o, b, h)):
            self.assertEqual(r['object_id'], self.git('rev-parse', commit + ':shared'))
            self.assertEqual(r['path_hex'], 'shared'.encode().hex())
        self.assertEqual(s['snapshot']['conflict_stages_sha256'], digest(stages))

    def test_delete_modify_conflict(self):
        self.git('rm', '--', 'shared')
        self.git('commit', '-qm', 'delete')
        b = self.git('rev-parse', 'HEAD')
        self.git('checkout', '-qb', 'topic', self.o)
        h = self.commit('shared', 'modified\n')
        s = self.snap(b, h)
        self.assertEqual(s['snapshot']['state'], 'conflicted')
        self.assertEqual([r['stage'] for r in s['conflict_stages']], [1, 3])

    def test_conflict_path_with_tabs_and_newlines(self):
        name = 'tab\tline\nfile'
        o = self.commit(name, 'original\n')
        b = self.commit(name, 'base\n')
        self.git('checkout', '-qb', 'topic', o)
        h = self.commit(name, 'head\n')
        s = self.snap(b, h)
        self.assertEqual({r['path_hex'] for r in s['conflict_stages']}, {name.encode().hex()})

    def test_base_advance_changes_identity(self):
        b, h = self.branches()
        s = self.snap(b, h)
        self.git('checkout', '-q', 'main')
        new = self.commit('new', 'new\n')
        self.assertNotEqual(s['snapshot_id'], self.snap(new, h)['snapshot_id'])
        self.assertEqual(s, self.snap(b, h))

    def test_invalid_ref_and_blob_rejected(self):
        for bad in ('main', '--help', self.git('rev-parse', 'HEAD:shared'), self.o[:8]):
            with self.assertRaises(ValueError): self.snap(bad, self.o)

    def test_path_bytes(self):
        h = self.commit('tab\tnewline\nfile', 'data')
        self.assertEqual(self.snap(self.o, h)['head_changes'], ['tab\tnewline\nfile'.encode().hex()])

    def test_shallow_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            subprocess.check_call(['git','clone','-q','--depth=1',self.root.as_uri(),d])
            with self.assertRaises(ValueError): snapshot(d,'atto-lang/example',1,self.o,self.o)


class StageParserTests(unittest.TestCase):
    def test_stage_subsets_and_order(self):
        tree = b'a' * 40 + b'\0'
        records = [b'100644 ' + b'b' * 40 + b' ' + str(i).encode() + b'\tfile\0' for i in (1, 2, 3)]
        for mask in range(8):
            selected = [r for i, r in enumerate(records) if mask & (1 << i)]
            for perm in itertools.permutations(selected):
                _, stages = parse_merge_tree(tree + b''.join(perm), 40, 1)
                self.assertEqual([r['stage'] for r in stages], [i+1 for i in range(3) if mask & (1 << i)])
        for bad in (records[0] + records[0], records[0].replace(b' 1\t', b' 4\t'), b'bad\0', records[0][:-1]):
            with self.assertRaises(ValueError): parse_merge_tree(tree + bad, 40, 1)
        with self.assertRaises(ValueError): parse_merge_tree(tree + records[0], 40, 0)


class EvidenceTests(unittest.TestCase):
    def test_exhaustive_identity_mutations(self):
        expected = dict(snapshot_id='a'*64, candidate_tree='b'*40, compiler_sha256='a'*64,
                        config_sha256='a'*64, static_manifest_sha256='a'*64,
                        test_inventory_sha256='a'*64, coverage_map_id='a'*64, artifact_sha256='a'*64,
                        backend='llvm', target='linux')
        keys = list(expected)
        for bits in itertools.product((False, True), repeat=len(keys)):
            actual = {k: ('c'*len(v) if bit else v) for (k,v),bit in zip(expected.items(),bits)}
            self.assertEqual(match_evidence(expected, actual), 'STALE' if any(bits) else 'IDENTITY_MATCH')
        for k in keys:
            actual = dict(expected); del actual[k]
            self.assertEqual(match_evidence(expected, actual), 'UNKNOWN')
        for v in (None, '', 'A'*64, 1):
            self.assertEqual(match_evidence(expected, dict(expected, candidate_tree=v)), 'UNKNOWN')
        self.assertEqual(match_evidence(expected, dict(expected, extra='x')), 'UNKNOWN')


if __name__ == '__main__': unittest.main()
