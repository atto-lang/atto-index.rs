"""Run with atto-index, Rust diagnostics_v4_move and its compiler revision."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

index, reporter, sha = sys.argv[1:]
source = 'pub fnc main(): int {\r\n /* 😀 */ val owner = 1; val dest = take! owner; return owner; }'
raw = source.encode()
run = subprocess.run([reporter, sha], input=raw, capture_output=True)
assert run.returncode == 1 and not run.stderr
report = json.loads(run.stdout)
expected = dict(compiler='atto-source.rs', backend='wasm', target='wasm32-browser',
                unit='main.atto', compiler_version='0.2.0', compiler_git_sha=sha,
                source_sha256=hashlib.sha256(raw).hexdigest())
request = dict(source=source, expected=expected, report=report)


def cli(*args, data=request, invalid=False):
    p = subprocess.run([index, 'diagnostics', *args], input=json.dumps(data),
                       capture_output=True, text=True)
    if invalid:
        assert p.returncode == 1 and not p.stdout, p
        return
    assert p.returncode == 0, p.stderr
    return json.loads(p.stdout)


assert cli('audit')['diagnostics_checked'] == 1
item, = cli('editor')['diagnostics']
assert item['code'] == 'E_MOVED' and item['category'] == 'ownership'
assert item['related'][0]['role'] == 'origin'
for loc, word in [(item['location'], b'owner'), (item['related'][0]['location'], b'take!')]:
    assert raw[loc['byte_start']:loc['byte_end']] == word
    prefix = raw[:loc['byte_start']].decode().split('\n')[-1]
    assert loc['range']['start'] == dict(line=1, character=len(prefix.encode('utf-16-le')) // 2)
    assert loc['preview'] is None
assert item['location']['byte_start'] == raw.rindex(b'owner')
with tempfile.TemporaryDirectory() as tmp:
    db = str(Path(tmp)/'history.sqlite')
    assert cli('import', db)['reports_added'] == 1
    stored = cli('history', db, 'E_MOVED')['history'][0]['inspection']
    assert stored['diagnostics'] == report['diagnostics']
    assert stored['catalog_entries'][0]['status'] == 'registered'

for key in ['primary_span', 'related']:
    for start, end in [(4, 2), (-1, 1), (0, len(raw)+1), (False, 3),
                       (0, raw.index('😀'.encode())+1), (raw.index(b'\n'),len(raw))]:
        bad = deepcopy(request)
        entry = bad['report']['diagnostics'][0]
        span = entry[key] if key == 'primary_span' else entry[key][0]['span']
        span.update(start_byte=start, end_byte=end)
        cli('editor', data=bad, invalid=True)
for change in [dict(category='misc'), dict(phase='fake'), dict(fixes=['edit']),
               dict(related=report['diagnostics'][0]['related']*9), dict(position=None)]:
    bad = deepcopy(request)
    bad['report']['diagnostics'][0].update(change)
    cli('audit', data=bad, invalid=True)
for sample in [b'', raw.replace(b'return owner', b'return dest'), raw+b'x'*65536]:
    p = subprocess.run([reporter, sha], input=sample, capture_output=True)
    assert p.returncode == 2 and not p.stdout
print('V4 compiler, audit, editor, history, malformed spans and unsupported inputs passed')
