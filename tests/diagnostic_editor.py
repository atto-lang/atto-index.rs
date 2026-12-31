"""Run with an atto-index binary, the JS v3 reporter, its SHA, attoc and its SHA."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

index, js, js_sha, rust, rust_sha = sys.argv[1:]
unit = 'main.atto'
history = 'atto_index_diagnostic_history'
editor = 'atto_index_diagnostic_editor'


def request(source, accepted=False):
    if accepted:
        src.write_bytes(source.encode())
        args = [rust, '--diagnostics-v3', src, unit, rust_sha]
        identity = dict(compiler='atto-source.rs', compiler_version='0.2.0',
                        compiler_git_sha=rust_sha, backend='wasm', target='wasm32-browser')
    else:
        args = ['node', js, unit, js_sha]
        identity = dict(compiler='atto-source.js', compiler_version='diagnostics-v3',
                        compiler_git_sha=js_sha, backend='js', target='esm')
    p = subprocess.run(args, input=source.encode(), capture_output=True)
    assert p.returncode == int(not accepted), p.stderr
    identity.update(unit=unit, source_sha256=hashlib.sha256(source.encode()).hexdigest())
    return dict(source=source, expected=identity, report=json.loads(p.stdout))


def project(q, invalid=False):
    p = subprocess.run([index, 'diagnostics', 'editor'], input=json.dumps(q),
                       text=True, capture_output=True)
    if invalid:
        assert p.returncode and not p.stdout
        return
    assert p.returncode == 0, p.stderr
    return json.loads(p.stdout)


def mcp(db, calls):
    env = os.environ.copy()
    env.pop('ATTO_INDEX_DIAGNOSTIC_HISTORY', None)
    if db:
        env['ATTO_INDEX_DIAGNOSTIC_HISTORY'] = str(db)
    messages = [dict(id=1, method='initialize', params=dict(protocolVersion='2025-06-18',
                capabilities={}, clientInfo=dict(name='test', version='1'))),
                dict(method='notifications/initialized'), dict(id=2, method='tools/list')]
    for i, (name, arguments) in enumerate(calls, 3):
        messages.append(dict(id=i, method='tools/call', params=dict(name=name, arguments=arguments)))
    payload = ''.join(json.dumps(dict(jsonrpc='2.0', **m))+'\n' for m in messages)
    out = subprocess.check_output([index, 'serve', '--mcp', '--db', semantic],
                                  text=True, input=payload, env=env)
    responses = [json.loads(line)['result'] for line in out.splitlines()]
    tools = {t['name'] for t in responses[1]['tools']}
    assert editor in tools and (history in tools) == bool(db)
    return responses[2:]


with tempfile.TemporaryDirectory() as tmp:
    src, semantic, db = [Path(tmp)/x for x in ('main.atto', 'semantic.db', 'history.db')]
    for word in ['throw!', 'raise!', 'panic!']:
        prefix = 'fnc main() : int {\r\n/* 😀 */ '
        q = request(prefix + word + 'x; }')
        result = project(q)
        loc = result['diagnostics'][0]['location']
        assert loc['range']['start'] == dict(line=1, character=9)
        assert loc['range']['end']['character'] == 9 + len(word)
        assert loc['byte_start'] == len(prefix.encode())
        assert loc['preview']['replacement'] == word+' '
        assert not result['can_apply_fixes']
    source = 'fnc main() : int {\r\n  val mut int x = 1; return x; }'
    warning = request(source, True)
    loc = project(warning)['diagnostics'][0]['location']
    assert loc['preview']['expected_text'] == 'mut'
    raw = source.encode()
    assert raw[loc['byte_start']:loc['byte_end']] == b'mut'
    fixed = raw[:loc['byte_start']] + raw[loc['byte_end']:]
    assert not project(request(fixed.decode(), True))['diagnostics']
    for change in ['source', 'fix', 'point', 'unknown']:
        altered = deepcopy(q)
        item = altered['report']['diagnostics'][0]
        if change == 'source':
            altered['source'] += ' '
        elif change == 'fix':
            item['fixes'] = ['untrusted']
        elif change == 'point':
            item['position']['col'] = 1
            assert project(altered)['diagnostics'][0]['location']['preview'] is None
            continue
        else:
            item.update(position=None, precision='unknown')
            assert project(altered)['diagnostics'][0]['location'] is None
            continue
        project(altered, True)
    code = dict(code='E_BANG_KEYWORD_WHITESPACE')
    disabled, projected = mcp(None, [(history, code), (editor, q)])
    assert disabled['isError'] and projected['structuredContent'] == result
    mixed = deepcopy(warning)
    mixed['report']['diagnostics'].append(dict(warning['report']['diagnostics'][0],
                                               code='E_TYPE', severity='error'))
    mixed['report']['outcome'] = 'rejected'
    data = '\n'.join(map(json.dumps, [q]*26 + [warning, mixed]))
    subprocess.run([index, 'diagnostics', 'import', db], input=data, text=True, check=True)
    before = db.read_bytes()
    hit, miss, bad = mcp(db, [(history, code), (history, dict(**code, backend='wasm')),
                              (history, dict(**code, path='unexpected'))])
    rows = hit['structuredContent']
    assert rows['truncated'] and len(rows['history']) == 25
    assert rows['history'][0]['sequence'] == 26
    assert set(rows['history'][0]) == {'sequence','unit','backend','source_sha256'}
    assert not miss['structuredContent']['history'] and bad['isError']
    assert db.read_bytes() == before and not semantic.exists()
    warnings = dict(code='W_REDUNDANT_VAL_MUT')
    assert [r['sequence'] for r in mcp(db, [(history, warnings)])[0]['structuredContent']['history']] == [28, 27]
    with sqlite3.connect(db) as conn:
        conn.execute('DROP TABLE diagnostic_codes')
    conn.close()
    assert len(mcp(db, [(history, code)])[0]['structuredContent']['history']) == 25
print('Editor projections, warning recheck and opt-in MCP history passed')
