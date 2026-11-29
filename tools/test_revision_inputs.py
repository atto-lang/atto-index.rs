import itertools
import unittest
from revision_inputs import bind
from interface_projection import sha, canonical
from test_interface_projection import rows, SOURCE, UNIT


def receipt(source=SOURCE, producer='atto-source.rs', version='v1', position=1,
            toolchain='a'*64, config='b'*64, backend='wasm', target='wasm32'):
    r = rows(producer,version,source)
    r[1]['line'] = position
    facts = b'\n'.join(canonical(x) for x in r)+b'\n'
    return bind(facts,source,unit=UNIT,producer=producer,version=version,
                facts_pin=sha(facts),source_pin=sha(source),toolchain_pin=toolchain,
                config_pin=config,backend=backend,target=target)


class Inputs(unittest.TestCase):
    def test_input_partition(self):
        base = receipt()
        identities = set()
        for mask in itertools.product((False, True), repeat=8):
            s,p,v,l,t,c,b,g = mask
            result=receipt(SOURCE+b' ' if s else SOURCE, 'atto-source.java' if p else 'atto-source.rs',
                           'v2' if v else 'v1',2 if l else 1,'c'*64 if t else 'a'*64,
                           'd'*64 if c else 'b'*64,'llvm' if b else 'wasm','arm64' if g else 'wasm32')
            self.assertEqual(result['interfaces'],base['interfaces'])
            self.assertEqual(result['implementation_input_sha256']==base['implementation_input_sha256'],not s)
            self.assertEqual(result['analysis_input_sha256']==base['analysis_input_sha256'],not any(mask))
            self.assertNotIn(result['analysis_input_sha256'],identities)
            identities.add(result['analysis_input_sha256'])
            for key in ('implementation_complete','analysis_complete','manifest_eligible',
                        'can_reuse_analysis','can_skip_tests','merge_eligible'):
                self.assertIs(result[key],False)
        self.assertEqual(len(identities),256)

    def test_wrong_pins_and_targets(self):
        facts=b'\n'.join(canonical(x) for x in rows())+b'\n'
        kw=dict(unit=UNIT,producer='atto-source.rs',version='v1',facts_pin=sha(facts),
                source_pin=sha(SOURCE),toolchain_pin='a'*64,config_pin='b'*64,backend='wasm',target='wasm32')
        self.assertEqual(bind(facts,SOURCE,**kw),receipt())
        for field,value in [('facts_pin','f'*64),('source_pin','f'*64),('toolchain_pin','bad'),
                            ('config_pin',True),('target',''),('target','x\0'),('backend','x'*257)]:
            with self.assertRaises(ValueError): bind(facts,SOURCE,**dict(kw,**{field:value}))
        with self.assertRaises(ValueError): bind(facts,SOURCE+b' ',**kw)

if __name__=='__main__': unittest.main()
