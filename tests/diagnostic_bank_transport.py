"""Check catalog-to-history transport using synthetic reports, without a compiler."""
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path


def cli(*args, data=''):
    result = subprocess.run([sys.argv[1], 'diagnostics', *args], text=True,
                            input=data, capture_output=True, check=True)
    return json.loads(result.stdout)


def request(backend, code, severity):
    identity = dict(unit='fixture.atto', source_sha256=hashlib.sha256(b'x').hexdigest(),
                    compiler='fixture', compiler_version='1', compiler_git_sha='1'*40,
                    backend=backend, target='fixture')
    item = dict(code=code, severity=severity, message='fixture', position=None,
                precision='unknown', expected=None, actual=None, fixes=[], rule=None)
    failed = severity in ('error', 'internal_error')
    report = dict(identity, schema='atto-compiler-diagnostics-v3',
                  profile_compliance='NOT_VERIFIED',
                  outcome='rejected' if failed else 'accepted', diagnostics=[item])
    return json.dumps(dict(expected=identity, source='x', report=report))


def main():
    bank = cli('list')
    cases = []
    for code, definition in bank['definitions'].items():
        owner = definition['owner']
        for backend in (['rs', 'java', 'llvm', 'net', 'forge', 'wasm', 'js', 'cranelift', 'hdl']
                        if owner == 'shared' else [owner]):
            cases.append((backend, code, code, definition['severity']))
        if 'legacy' in definition:
            cases.append((owner, definition['legacy'], code, definition['severity']))
    with tempfile.TemporaryDirectory() as directory:
        db = str(Path(directory)/'history.sqlite')
        for i in range(0, len(cases), 100):
            batch = cases[i:i+100]
            payload = '\n'.join(request(b, c, s) for b, c, _, s in batch)
            assert cli('import', db, data=payload)['reports_added'] == len(batch)
            rows = cli('history', db)['history'][:len(batch)]
            assert len(rows) == len(batch)
            for row, (backend, code, key, _) in zip(reversed(rows), batch):
                inspection = row['inspection']
                assert inspection['compiler_identity']['backend'] == backend
                entry, = inspection['catalog_entries']
                assert entry['reported'] == code and entry['status'] == 'registered'
                assert entry['definition'] == bank['definitions'][key]
    print(len(cases), 'synthetic transports passed')


if __name__ == '__main__':
    main()
