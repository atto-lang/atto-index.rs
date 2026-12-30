import itertools
import json
import unittest
from interface_projection import project, sha, canonical, PRODUCERS

SOURCE = b'fnc choose(int a, bool b): int { return a; }\n'
UNIT = 'src/日本.atto'


def rows(producer='atto-source.rs', version='v1', source=SOURCE):
    return [dict(kind='unit', schema='atto-index-facts-v1', unit=UNIT, source_sha256=sha(source),
                 compiler=producer, compiler_version=version, outcome='accepted', diagnostic=None),
            dict(kind='function', id='choose/2', qname='choose', arity=2, owner='top', ret='int', suspends=False,
                 coverage='full', gaps=[], rejected=None, line=1),
            dict(kind='binding', id='choose/2#a@0', fn='choose/2', name='a', type='int', mutable=False, role='param', param_index=0),
            dict(kind='binding', id='choose/2#b@0', fn='choose/2', name='b', type='bool', mutable=False, role='param', param_index=1)]


def run(r, source=SOURCE, pin=None):
    raw = b'\n'.join(canonical(x) for x in r)+b'\n'
    return project(raw, source, UNIT, r[0]['compiler'], r[0]['compiler_version'], pin or sha(raw))


class Projection(unittest.TestCase):
    def test_all_declared_interface_states(self):
        seen = set()
        for ta,tb,ma,mb,ret,swap in itertools.product(('int','bool'),('int','bool'),(False,True),(False,True),('int','bool','void'),(False,True)):
            r=rows(); r[1]['ret']=ret
            r[2].update(type=ta,mutable=ma,param_index=int(swap))
            r[3].update(type=tb,mutable=mb,param_index=1-int(swap))
            got=run(r)['signatures']['choose/2']
            ordered=sorted([[int(swap),'a',ta,ma],[1-int(swap),'b',tb,mb]])
            expected=sha(canonical(['atto-declared-scalar-interface-v1',UNIT,'choose/2','choose',2,'top',ret,False,ordered]))
            self.assertEqual(got,expected); self.assertNotIn(got,seen); seen.add(got)
        self.assertEqual(len(seen),96)

    def test_permutations_and_producer_independence(self):
        expected=run(rows())['signatures']
        for p in sorted(PRODUCERS):
            for order in itertools.permutations((1,2,3)):
                r=rows(p,'another-version');r[1].update(coverage='partial',gaps=['body-not-exported'],line=0)
                report=run([r[0],*(r[i] for i in order)])
                self.assertEqual(report['signatures'],expected)
                for k in ('interface_complete','manifest_eligible','can_reuse_analysis','can_skip_tests','merge_eligible'):
                    self.assertIs(report[k],False)

    def test_mutations(self):
        for mask in itertools.product((False,True),repeat=10):
            r=rows()
            if mask[0]:r[0]['source_sha256']='0'*64
            if mask[1]:r[1]['arity']=True
            if mask[2]:r[1]['suspends']=True
            if mask[3]:r[1]['owner']='actor:A'
            if mask[4]:r[1]['coverage']='partial'
            if mask[5]:r[2]['mutable']=0
            if mask[6]:r[2]['param_index']=True
            if mask[7]:r[3]['param_index']=0
            if mask[8]:r[3]['id']='other'
            if mask[9]:r[2]['role']='self'
            if any(mask):
                with self.assertRaises(ValueError):run(r)
            else:self.assertEqual(len(run(r)['signatures']),1)

    def test_negative_and_body_non_equivalence(self):
        a=rows(); b=rows(source=SOURCE+b' ')
        self.assertEqual(run(a)['signatures'],run(b,SOURCE+b' ')['signatures'])
        self.assertNotEqual(run(a)['source_sha256'],run(b,SOURCE+b' ')['source_sha256'])
        for bad in (a[:-1],a+[a[2]],a+[a[1]],a+[dict(kind='site',fn='unknown/0')]):
            with self.assertRaises(ValueError):run(bad)
        with self.assertRaises(ValueError):run(a,pin='0'*64)
        with self.assertRaises(ValueError):run(a,source=SOURCE+b' ')
        raw=b'\n'.join(canonical(x) for x in a)+b'\n'
        for bad in (raw.replace(b'"mutable":false',b'"mutable":false,"mutable":false',1),raw[:-1],raw.replace(b'"arity":2',b'"arity":2.0')):
            with self.assertRaises(ValueError):project(bad,SOURCE,UNIT,'atto-source.rs','v1',sha(bad))

if __name__=='__main__': unittest.main()
