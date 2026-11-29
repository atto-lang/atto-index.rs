"""Offline Chromium UI tests with an in-page fixture transport; not HTTP integration."""
from pathlib import Path
from playwright.sync_api import sync_playwright, expect
ROOT = Path(__file__).resolve().parent
TOKEN = 'a' * 64
MARKER = '<b>literal source text</b>'
with sync_playwright() as p:
    browser = p.chromium.launch(executable_path='/usr/bin/chromium', headless=True, args=['--no-sandbox'])
    for service, query, title in [('coverage','call list_coverage_maps','AttoCoverage'), ('index','call atto_index_resolve\ntarget = "main"','AttoIndex')]:
        page = browser.new_page(); network = []; errors = []
        page.on('request', lambda req: network.append(req.url))
        page.on('pageerror', lambda err: errors.append(str(err)))
        html = (ROOT/'index.html').read_text().replace('<link rel="stylesheet" href="/style.css">','').replace('<script src="/app.js" defer></script>','')
        page.set_content(html); page.add_style_tag(content=(ROOT/'style.css').read_text())
        page.evaluate('''fixture => { window.calls = []; window.fetch = async (path, opts) => {
          window.calls.push({path, opts});
          if (opts.headers.Authorization !== 'Bearer ' + fixture.token) return new Response('', {status:401});
          if (path === '/api/v1/schema') return Response.json({service:fixture.service,examples:[{label:'First',query:fixture.query},{label:'Second',query:fixture.query+'\\nlimit = 10'}]});
          if (path === '/api/v1/query') { const {query} = JSON.parse(opts.body); if(query === 'invalid') return new Response('',{status:400}); return Response.json({evidence:'unknown',query,source:fixture.marker}); }
          return new Response('',{status:404});
        }; }''', dict(token=TOKEN, service=service, query=query, marker=MARKER))
        page.add_script_tag(content=(ROOT/'app.js').read_text())
        expect(page.locator('#run')).to_be_disabled()
        page.locator('#token').fill('bad'); page.locator('#connect button').click(); expect(page.locator('#status')).to_have_text('Invalid session token format.')
        assert page.evaluate('calls.length') == 0
        page.locator('#token').fill('b'*64); page.locator('#connect button').click(); expect(page.locator('#status')).to_have_text('Request failed (401)')
        page.locator('#token').fill(TOKEN); page.locator('#connect button').click(); expect(page.locator('h1')).to_have_text(title); expect(page.locator('#run')).to_be_enabled()
        assert page.locator('#token').input_value() == ''
        page.locator('#examples').select_option('1'); expect(page.locator('#aql')).to_have_value(query+'\nlimit = 10')
        page.locator('#run').click(); expect(page.locator('#result')).to_contain_text(MARKER); assert page.locator('#result b').count() == 0
        expect(page.locator('#result')).to_contain_text('unknown')
        assert page.evaluate("calls.at(-1).opts.method") == 'POST'
        assert page.evaluate("calls.at(-1).opts.credentials") == 'omit'
        page.locator('#aql').fill('invalid'); page.locator('#run').click(); expect(page.locator('#result')).to_have_text('Request failed (400)')
        page.locator('#token').fill('b'*64); page.locator('#connect button').click(); expect(page.locator('#run')).to_be_disabled(); expect(page.locator('#result')).to_have_text('No query executed.')
        assert not network and not errors, (network, errors)
        print(service+': PASS (session, examples, request, literal result, error, reset, offline)')
        page.close()
    browser.close()
