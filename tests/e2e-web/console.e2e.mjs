/** The console that `atto-index serve` opens, in real browsers, with real
 * `serve --mcp` processes as its agents. */
import test, { before } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { ENGINES, REPO, build, openPage, start } from './harness.mjs';

const EVIL = '<img src=x onerror=alert(1)>' + 'W'.repeat(60);
let cli;
before(() => { cli = build('Cargo.toml', 'atto-index'); });

/** A workspace with the checked-in facts for src/pay.atto. */
function workspace() {
  const root = mkdtempSync(join(tmpdir(), 'atto-console-'));
  mkdirSync(join(root, 'src'));
  const source = join(root, 'src/pay.atto');
  copyFileSync(join(REPO, 'tests/fixtures/src/pay.atto'), source);
  const done = spawnSync(cli, ['ingest', join(REPO, 'tests/fixtures/pay.jsonl'), '--source', source, '--db', join(root, '.atto/index/static.sqlite')], { encoding: 'utf8' });
  assert.equal(done.status, 0, done.stderr);
  return root;
}

async function serve(t, root, ...flags) {
  const server = await start(cli, ['serve', '--port', '0', '--root', root, ...flags], /(http:\/\/127\.0\.0\.1:\d+\/)#token=(\w+)/, { ATTO_WEB_TOKEN: undefined });
  t.after(server.stop);
  return { link: server.match[0], address: server.match[1], token: server.match[2], stop: server.stop };
}

function agent(t, root, name, ...flags) {
  const child = spawn(cli, ['serve', '--mcp', '--root', root, ...flags], { stdio: ['pipe', 'pipe', 'inherit'] });
  t.after(() => child.kill('SIGKILL'));
  let text = '', id = 0;
  const waiting = new Map();
  child.stdout.on('data', chunk => {
    text += chunk;
    for (let end; (end = text.indexOf('\n')) >= 0; text = text.slice(end + 1)) {
      const reply = JSON.parse(text.slice(0, end));
      waiting.get(reply.id)?.(reply);
    }
  });
  const send = message => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
  const ask = (method, params) => new Promise(resolve => { waiting.set(++id, resolve); send({ id, method, params }); });
  const ready = ask('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name, version: '1' } })
    .then(() => send({ method: 'notifications/initialized' }));
  return { child, ready, call: async (tool, args) => { await ready; return ask('tools/call', { name: 'atto_index_' + tool, arguments: args }); } };
}

const shows = (page, id, pattern) => page.waitForFunction(
  ([where, wanted]) => new RegExp(wanted, 's').test(document.getElementById(where).textContent), [id, pattern.source], { timeout: 20_000 });

for (const engine of ENGINES) {
  test(engine + ': the printed link opens every page and forgets the token in the address', async t => {
    const server = await serve(t, workspace());
    const page = await openPage(t, engine);
    await page.goto(server.link);
    await shows(page, 'status', /Live/);
    assert.ok(!page.url().includes('token'), page.url());
    await shows(page, 'panel-overview', /The index matches your files.*Files1.*Functions5/);
    await page.reload();
    await shows(page, 'panel-overview', /Files1/);

    await page.focus('#tab-overview');
    for (const name of ['agents', 'server', 'query', 'controls', 'overview']) {
      await page.keyboard.press('ArrowRight');
      assert.equal(await page.evaluate(() => document.activeElement.id), 'tab-' + name);
      assert.ok(await page.locator('#panel-' + name).isVisible());
      assert.equal(await page.locator('[role=tabpanel]:visible').count(), 1);
    }
    await page.click('#tab-server');
    await page.fill('#tool-filter', 'transitive callers');
    await shows(page, 'tools', /atto_index_callers/);
    assert.ok(await page.locator('#tools li').count() < 8);
    await page.click('#tab-query');
    await page.press('#query', 'Control+Enter');
    await shows(page, 'result', /"qname": "main"/);
    assert.deepEqual(page.problems, []);
  });

  test(engine + ': nothing is wider than a phone, in light or dark', async t => {
    const root = workspace();
    const server = await serve(t, root, '--allow-control');
    const evil = agent(t, root, EVIL);
    await evil.call('callers', { target: 'calculate_tax' });
    // The same name among the earlier sessions, which are drawn differently.
    const gone = agent(t, root, EVIL, '--agent-history');
    await gone.call('resolve', { target: 'main' });
    gone.child.stdin.end();
    const page = await openPage(t, engine);
    await page.setViewportSize({ width: 375, height: 700 });
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme });
      await page.goto(server.address);
      await page.goto(server.link);
      for (const name of ['overview', 'agents', 'server', 'query', 'controls']) {
        await page.click('#tab-' + name);
        await shows(page, 'panel-agents', /atto_index_callers.*Earlier.*onerror/);
        const [inside, outside] = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
        assert.ok(inside <= outside, `${name}: ${inside} > ${outside}`);
      }
    }
    assert.equal(await page.locator('#console img').count(), 0);
    assert.deepEqual(page.problems, []);
  });

  test(engine + ': an agent appears, keeps its place while the page updates, and can be disconnected', async t => {
    const root = workspace();
    const server = await serve(t, root, '--allow-control');
    const page = await openPage(t, engine);
    await page.goto(server.link);
    await page.click('#tab-agents');
    await shows(page, 'panel-agents', /No agent is connected/);
    const one = agent(t, root, EVIL, '--agent-history');
    assert.equal((await one.call('resolve', { target: 'main' })).result.isError, false);
    await shows(page, 'panel-agents', /onerror.*Connected.*Calls1/);
    await page.locator('#panel-agents summary').click();
    const button = page.locator('#panel-agents button');
    await button.focus();
    await one.call('describe', { target: 'nowhere' });
    await shows(page, 'panel-agents', /Calls2.*Errors1/);
    assert.ok(await button.evaluate(b => b === document.activeElement), 'an update must not take the focus away');
    assert.ok(await page.locator('#panel-agents details').evaluate(d => d.open), 'nor close what was opened');
    await page.keyboard.press('Enter');
    await shows(page, 'panel-agents', /Press again to disconnect/);
    await page.keyboard.press('Enter');
    await shows(page, 'panel-agents', /Will stop at its next request/);
    const ended = new Promise(resolve => one.child.once('exit', resolve));
    assert.equal((await one.call('resolve', { target: 'main' })).error.code, -32010);
    assert.equal(await ended, 0);
    await shows(page, 'panel-agents', /No agent is connected.*Disconnected from this console/);
    assert.ok(await page.locator('#live-count').isHidden());
    assert.deepEqual(page.problems, []);
  });
}

test('an agent without a history leaves no trace on the page', async t => {
  const root = workspace();
  const server = await serve(t, root);
  const page = await openPage(t, ENGINES[0]);
  await page.goto(server.link);
  await page.click('#tab-agents');
  const one = agent(t, root, 'passing-by');
  await one.call('resolve', { target: 'main' });
  await shows(page, 'panel-agents', /passing-by.*Connected.*Calls1/);
  one.child.stdin.end();
  await shows(page, 'panel-agents', /No agent is connected/);
  const text = await page.locator('#console').textContent();
  assert.ok(!/passing-by|Earlier/.test(text), text);
  assert.deepEqual(page.problems, []);
});

test('controls are disabled and explained unless the operator allows them', async t => {
  const root = workspace();
  const server = await serve(t, root);
  await agent(t, root, 'someone').call('resolve', { target: 'main' });
  const page = await openPage(t, ENGINES[0]);
  await page.goto(server.link);
  await page.click('#tab-controls');
  await shows(page, 'panel-controls', /Controls are off.*--allow-control/);
  for (const action of ['refresh', 'disconnect']) {
    const buttons = page.locator(`[data-action=${action}]`);
    await page.waitForFunction(wanted => document.querySelector(`[data-action=${wanted}]`), action);
    for (let index = 0; index < await buttons.count(); index++) assert.ok(await buttons.nth(index).isDisabled(), action);
  }
});

test('a changed file is noticed, and a refresh that fails says why', async t => {
  const root = workspace();
  const server = await serve(t, root, '--allow-control', '--attoc', join(root, 'no-such-compiler'));
  const page = await openPage(t, ENGINES[0]);
  await page.goto(server.link);
  await shows(page, 'panel-overview', /The index matches your files/);
  writeFileSync(join(root, 'src/new.atto'), 'pub fnc main(): int { return 0; }\n');
  await shows(page, 'panel-overview', /1 file changed since the last update.*src\/new\.atto/);
  await page.click('#tab-controls');
  await page.click('[data-kind=changed]');
  await shows(page, 'panel-controls', /Refresh failed.*No such file/);
});

test('a wrong token is refused, and a stopped console says so and keeps the last numbers', async t => {
  const server = await serve(t, workspace());
  const page = await openPage(t, ENGINES[0]);
  await page.goto(server.address);
  assert.ok(await page.locator('#console').isHidden());
  await page.fill('#token', '0'.repeat(64));
  await page.click('#connect');
  await shows(page, 'signin-error', /not accepted/);
  await page.fill('#token', server.token);
  await page.keyboard.press('Enter');
  await shows(page, 'status', /Live/);
  await server.stop();
  await shows(page, 'status', /Not answering/);
  assert.match(await page.locator('#panel-overview').innerText(), /Files/, 'the last numbers stay on screen');
});
