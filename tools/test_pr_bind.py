import hashlib
import itertools
import unittest
from test_pr_snapshot import SnapshotTests as GitFixture
from pr_bind import bind, load

class BindingTests(GitFixture):
    def setup_reports(self):
        self.b = self.commit('a.atto', 'base\n')
        self.git('checkout', '-qb', 'topic', self.o)
        self.h = self.commit('b.atto', 'head\n')
        s = self.snap(self.b, self.h)
        self.expected = dict(snapshot_id=s['snapshot_id'], static_snapshot_id='1'*64,
            static_manifest_sha256='2'*64, coverage_map_id='3'*64, compiler_sha256='4'*64,
            config_sha256='5'*64, artifact_sha256='6'*64, backend='rs', target='wasm32')
        self.static = dict(schema='atto-pr-static-snapshot-v1', snapshot_id='1'*64,
            static_manifest_sha256='2'*64, source_sha256_by_unit={
            name:hashlib.sha256(data).hexdigest() for name,data in [('a.atto',b'base\n'),('b.atto',b'head\n')]})
        self.coverage = dict(schema='atto-pr-coverage-delta-v1', head_tree=s['snapshot']['candidate_tree'],
            head_manifest='2'*64, head_map='3'*64, compiler_sha256='4'*64, config_sha256='5'*64,
            head_artifact_sha256='6'*64, backend='rs', target='wasm32', head_has_eligible_run=True)

    def check(self):
        return bind(str(self.root), 'atto-lang/example', 1, self.b,self.h,self.static,self.coverage,self.expected)

    def test_binding_and_all_coverage_mutations(self):
        self.setup_reports()
        keys = ['head_tree','head_manifest','head_map','compiler_sha256','config_sha256','head_artifact_sha256','backend','target']
        original = self.coverage.copy()
        for bits in itertools.product((0,1),repeat=len(keys)):
            self.coverage = dict(original, **{k:'x' for k,bit in zip(keys,bits) if bit})
            result = self.check()
            self.assertEqual(result['static_status'],'SOURCE_BYTES_MATCH')
            self.assertEqual(result['coverage_status'],'STALE' if any(bits) else 'DECLARED_IDENTITY_MATCH')
            self.assertFalse(result['merge_authorized'])

    def test_missing_extra_wrong_source(self):
        self.setup_reports()
        old = self.static['source_sha256_by_unit'].copy()
        for changed in ({'a.atto':old['a.atto']},dict(old, **{'c.atto':'a'*64}),dict(old, **{'a.atto':'a'*64})):
            self.static['source_sha256_by_unit'] = changed
            self.assertEqual(self.check()['static_status'],'STALE')

    def test_no_run_and_no_report(self):
        self.setup_reports()
        self.coverage['head_has_eligible_run']=1
        self.assertEqual(self.check()['coverage_status'],'NO_ELIGIBLE_EVIDENCE')
        self.coverage=None
        self.assertEqual(self.check()['coverage_status'],'NOT_EXECUTED')

    def test_base_advance(self):
        self.setup_reports()
        self.git('checkout','-q','main')
        self.b=self.commit('new.atto','new\n')
        self.assertEqual(self.check()['reason'],'snapshot_mismatch')

    def test_conflict(self):
        self.setup_reports()
        self.git('checkout','-q','main')
        self.b=self.commit('shared','base\n')
        self.git('checkout','-q','topic')
        self.h=self.commit('shared','head\n')
        self.assertEqual(self.check()['reason'],'unresolved_conflict')

    def test_duplicate_json_key(self):
        p=self.root/'report.json';p.write_text('{"x":1,"x":2}')
        with self.assertRaises(ValueError): load(p)

if __name__=='__main__': unittest.main()
