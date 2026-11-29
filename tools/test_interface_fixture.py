"""Replay historical exact fact fixtures; not fresh compiler execution."""
from pathlib import Path
import unittest
from interface_projection import project, sha


class StoredFixture(unittest.TestCase):
    def test_bools_exact_rust_java_projection(self):
        root = Path('tests/parity')
        source = (root/'bools.atto').read_bytes()
        self.assertEqual(sha(source),'3f048c216a43244a43a5a2e3881c99ef1ca80458380baf67373526a790f8c1c2')
        expected = {'main/0':'ceb495609c4f86a77e97d39afd07f4631739fc0cdc5d3a0a7745bef49d099f75',
                    'pick/3':'2b92b0059b6af3c07f8011e5e8372240825634d5482577efdac35c378824b0c4'}
        for kind,version,pin in (
            ('rs','0.2.0','223de6af7280a26fec9da1631c5356e37dda055501bee9ed7cbad5a6cd1b747c'),
            ('java','java-checked-v1','684df1be5f8f7b4401724804d56cc02a9fbc51730132dc2b3c52ce2b6d8f43a3'),
        ):
            raw = (root/f'bools.{kind}.jsonl').read_bytes()
            report = project(raw,source,'src/bools.atto','atto-source.'+kind,version,pin)
            self.assertEqual(report['signatures'],expected)
            self.assertIs(report['manifest_eligible'],False)


if __name__=='__main__': unittest.main()
