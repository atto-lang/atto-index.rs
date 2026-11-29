import copy
import itertools
import unittest
import test_pr_snapshot as fixtures
from pr_bind import source_hashes
from pr_priority_request import prepare, load, static_snapshot_id
from pr_resolution import resolved_snapshot


class HandoffTests(unittest.TestCase):
    setUp = fixtures.SnapshotTests.setUp
    git = fixtures.SnapshotTests.git
    commit = fixtures.SnapshotTests.commit
    snap = fixtures.SnapshotTests.snap

    def reports(self):
        b = self.commit('a.atto', 'base\n')
        self.git('checkout', '-qb', 'topic', self.o)
        h = self.commit('b.atto', 'head\n')
        snap = self.snap(b, h)
        tree = snap['snapshot']['candidate_tree']
        actual = source_hashes(str(self.root), tree, len(tree))
        expected = dict(snapshot_id=snap['snapshot_id'], static_snapshot_id='1'*64,
                        static_manifest_sha256='2'*64, coverage_map_id='3'*64,
                        compiler_sha256='4'*64, expected_tests=['test-z', 'test-a'])
        receipt = dict(schema='atto-pr-static-snapshot-v1', snapshot_id='1'*64,
                       static_manifest_sha256='2'*64, source_sha256_by_unit=actual.copy(),
                       units={path:'5'*64 for path in actual})
        receipt['snapshot_id'] = expected['static_snapshot_id'] = static_snapshot_id('2'*64, receipt['units'])
        analysis = dict(base=dict(commit=b), head=dict(commit=h), merge_base=self.o,
                        compiler_binary_sha256='4'*64, merge_eligible=False,
                        candidate=dict(status='analyzed_declared_facts', tree=tree,
                                       resolution_commit=None, requires_resolution_review=False,
                                       rejected_units=[], static_receipt=receipt, merge_eligible=False),
                        conservative_impact=dict(candidate_included=True, complete=False,
                            merge_eligible=False, test_selection='unknown_full_suite_required',
                            seed_functions=['a.atto::f/0'], affected_functions=['a.atto::f/0','old.atto::gone/0']))
        return snap, actual, analysis, expected

    def test_complete_handoff_and_no_filtering(self):
        args = self.reports()
        report = prepare(*args)
        self.assertEqual(report['request']['expected_tests'], ['test-a','test-z'])
        self.assertIn('old.atto::gone/0', report['request']['affected_functions'])
        self.assertFalse(report['can_skip_tests'])
        self.assertFalse(report['merge_eligible'])
        self.assertTrue(report['full_inventory_required'])
        self.assertEqual(set(report['request']), {'map_id','source_tree','static_manifest_sha256',
                                               'snapshot_id','affected_functions','expected_tests'})

    def test_all_identity_mutations(self):
        snap, actual, analysis, expected = self.reports()
        mutations = [(['base','commit'],'a'*40), (['head','commit'],'b'*40),
            (['merge_base'],'c'*40), (['compiler_binary_sha256'],'9'*64),
            (['candidate','tree'],'d'*40), (['candidate','resolution_commit'],'e'*40),
            (['candidate','static_receipt','snapshot_id'],'6'*64),
            (['candidate','static_receipt','static_manifest_sha256'],'7'*64),
            (['candidate','static_receipt','source_sha256_by_unit','a.atto'],'8'*64),
            (['conservative_impact','candidate_included'],False),
            (['candidate','static_receipt','units','a.atto'],'9'*64)]
        for flags in itertools.product((False,True), repeat=len(mutations)):
            changed = copy.deepcopy(analysis)
            for flag,(path,value) in zip(flags,mutations):
                if flag:
                    target=changed
                    for k in path[:-1]: target=target[k]
                    target[path[-1]]=value
            if any(flags):
                with self.assertRaises(ValueError): prepare(snap,actual,changed,expected)
            else:
                self.assertFalse(prepare(snap,actual,changed,expected)['merge_eligible'])

    def test_bad_inventory_and_flags(self):
        snap,actual,analysis,expected=self.reports()
        for bad in ([], ['a','a'], [True], ['x\n'], ['é'*257], ['x']*4097):
            with self.assertRaises(ValueError): prepare(snap,actual,analysis,dict(expected,expected_tests=bad))
        for field,value in [('complete',0),('candidate_included',1),('merge_eligible',True),
                            ('test_selection','subset'),('affected_functions',[]),
                            ('affected_functions',['a.atto::f/0','a.atto::f/0']),
                            ('affected_functions',['a.atto::f/0','unqualified'])]:
            changed=copy.deepcopy(analysis);changed['conservative_impact'][field]=value
            with self.assertRaises(ValueError): prepare(snap,actual,changed,expected)
        for field,value in [('static_receipt',None),('rejected_units',[{}]),('requires_resolution_review',True)]:
            changed=copy.deepcopy(analysis);changed['candidate'][field]=value
            with self.assertRaises(ValueError): prepare(snap,actual,changed,expected)
        with self.assertRaises(ValueError): prepare(snap,actual,analysis,dict(expected,snapshot_id='9'*64))

    def test_resolution_identity_and_unresolved_candidate(self):
        snap,actual,analysis,expected=self.reports()
        b,h=analysis['base']['commit'],analysis['head']['commit']
        tree=snap['snapshot']['candidate_tree']
        commit=self.git('commit-tree',tree,'-p',b,'-p',h,'-m','resolution')
        resolved=resolved_snapshot(str(self.root),'atto-lang/example',1,b,h,commit)
        expected['snapshot_id']=resolved['snapshot_id']
        analysis['candidate']['resolution_commit']=commit
        analysis['candidate']['requires_resolution_review']=True
        self.assertEqual(prepare(resolved,actual,analysis,expected)['resolution_commit'],commit)
        with self.assertRaises(ValueError): prepare(snap,actual,analysis,expected)
        unresolved=copy.deepcopy(resolved);unresolved['snapshot']['candidate_tree']=None
        with self.assertRaises(ValueError): prepare(unresolved,actual,analysis,expected)

    def test_strict_json(self):
        p=self.root/'bad.json'
        for raw in ('{"a":1,"a":2}', '{"a":NaN}', '{"a":Infinity}', '{"a":-Infinity}', '{"a":1e999}'):
            p.write_text(raw)
            with self.assertRaises(ValueError): load(p)

if __name__ == '__main__': unittest.main()
