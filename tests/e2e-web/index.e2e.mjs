/** The atto-index web console in real browsers, over a database the real CLI
 * built from the checked-in compiler facts. */
import test, { before } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { ENGINES, REPO, build, openPage, start } from './harness.mjs';

const folder = mkdtempSync(join(tmpdir(), 'atto-index-'));
const db = join(folder, 'index.sqlite');
const source = join(folder, 'pay.atto');
const ingest = ['ingest', join(REPO, 'tests/fixtures/pay.jsonl'), '--source', source, '--db', db];
let cli, web;
before(() => {
  cli = build('Cargo.toml', 'atto-index');
  web = build('web/Cargo.toml', 'atto-index-web');
  copyFileSync(join(REPO, 'tests/fixtures/src/pay.atto'), source);
  const done = spawnSync(cli, ingest, { encoding: 'utf8' });
  assert.equal(done.status, 0, done.stderr);
});

async function serve(t, path = db) {
  const server = await start(web, [path, '0'], /Open (http:\/\/127\.0\.0\.1:\d+)\/ and paste session token: ([0-9a-f]{64})/);
  t.after(server.stop);
  const [, origin, token] = server.match;
  const post = (body, headers = {}) => fetch(origin + '/api/v1/query', {
    method: 'POST', body: JSON.stringify(body),
    headers: { 'content-type': 'application/json', origin, authorization: 'Bearer ' + token, ...headers }
  });
  return { origin, token, post };
}

const text = (page, id, pattern) => page.waitForFunction(
  ([where, wanted]) => new RegExp(wanted).test(document.getElementById(where).textContent), [id, pattern.source], { timeout: 20_000 });

async function connect(page, { origin, token }) {
  await page.goto(origin + '/');
  await page.fill('#token', token);
  await page.click('#connect button');
  await text(page, 'status', /Connected/);
}

/** Run a query in the page and return the JSON it shows. */
async function ask(page, query) {
  await page.fill('#aql', query);
  await page.click('#run');
  await page.waitForFunction(() => !document.getElementById('run').disabled);
  return page.locator('#result').innerText();
}

for (const engine of ENGINES) {
  test(engine + ': connects from a pasted token and answers each of its own examples', async t => {
    const server = await serve(t);
    const page = await openPage(t, engine);
    await page.goto(server.origin + '/');
    assert.ok(await page.locator('#run').isDisabled(), 'nothing can run before connecting');
    await connect(page, server);
    assert.equal(await page.locator('#title').innerText(), 'AttoIndex');
    assert.equal(await page.locator('#token').inputValue(), '', 'the token does not stay on screen');
    const examples = await page.locator('#examples option').count();
    assert.ok(examples > 0);
    for (let index = 0; index < examples; index++) {
      await page.selectOption('#examples', String(index));
      const query = await page.locator('#aql').inputValue();
      const answer = await ask(page, query);
      assert.doesNotThrow(() => JSON.parse(answer), query + ' gave ' + answer);
    }
    assert.deepEqual(page.problems, []);
  });

  test(engine + ': shows the same callees as the command line', async t => {
    const page = await openPage(t, engine);
    await connect(page, await serve(t));
    const shown = await ask(page, 'call atto_index_callees\ntarget = "main"\ndepth = 3');
    const printed = spawnSync(cli, ['callees', 'main', '3', '--db', db], { encoding: 'utf8' });
    assert.equal(printed.status, 0, printed.stderr);
    const names = value => [...new Set(JSON.stringify(value).match(/calculate_tax|apply_discount|process\w*/g))].sort();
    assert.ok(names(JSON.parse(printed.stdout)).length > 0, printed.stdout);
    assert.deepEqual(names(JSON.parse(shown)), names(JSON.parse(printed.stdout)));
  });
}

test('a bad query is refused and the session goes on', async t => {
  const page = await openPage(t, ENGINES[0]);
  await connect(page, await serve(t));
  for (const query of ['DROP TABLE functions', 'call no_such_tool', 'call atto_index_callers', '<img src=x onerror=alert(1)>']) {
    assert.match(await ask(page, query), /Request failed \(400\)/, query);
  }
  assert.equal(await page.locator('#result img').count(), 0);
  JSON.parse(await ask(page, 'call atto_index_resolve\ntarget = "main"'));
  assert.deepEqual(page.problems, []);
});

test('no query changes the database', async t => {
  const { post } = await serve(t);
  const before = readFileSync(db);
  for (const query of [
    'call atto_index_sql\nquery = "DELETE FROM functions"', 'call atto_index_ingest\npath = "/etc/hosts"',
    'call atto_index_refresh', 'call atto_index_resolve\ntarget = "main\'; DROP TABLE functions; --"'
  ]) await (await post({ query })).text();
  assert.ok(readFileSync(db).equals(before));
});

test('a wrong token is refused, and the right one works afterwards', async t => {
  const server = await serve(t);
  const page = await openPage(t, ENGINES[0]);
  await page.goto(server.origin + '/');
  for (const [token, message] of [['short', /Invalid session token/], ['0'.repeat(64), /401/]]) {
    await page.fill('#token', token);
    await page.click('#connect button');
    await text(page, 'status', message);
    assert.ok(await page.locator('#run').isDisabled());
  }
  await connect(page, server);
});

test('another website cannot ask, even with the token', async t => {
  const { post } = await serve(t);
  const query = { query: 'call atto_index_resolve\ntarget = "main"' };
  assert.equal((await post(query)).status, 200);
  for (const [headers, status] of [
    [{ origin: 'http://attacker.test' }, 403], [{ origin: 'null' }, 403],
    [{ authorization: '' }, 401], [{ 'content-type': 'text/plain' }, 415]
  ]) assert.equal((await post(query, headers)).status, status, JSON.stringify(headers));
  assert.equal((await post({ ...query, extra: 1 })).status, 422);
  assert.equal((await post({ query: 'x'.repeat(8193) })).status, 413);
});

test('queries keep working while the index is written again', async t => {
  const { post } = await serve(t);
  const writer = (async () => {
    for (let round = 0; round < 5; round++) {
      const child = spawn(cli, ingest, { stdio: 'ignore' });
      assert.equal(await new Promise(resolve => child.once('exit', resolve)), 0);
    }
  })();
  let writing = true;
  writer.finally(() => { writing = false; });
  let answers = 0;
  while (writing || answers < 5) {
    const response = await post({ query: 'call atto_index_resolve\ntarget = "main"' });
    assert.equal(response.status, 200, 'query ' + answers);
    assert.match(await response.text(), /main/);
    answers++;
  }
  await writer;
});

test('a missing database is an error, not a new empty file', async t => {
  const missing = join(folder, 'missing.sqlite');
  const { post } = await serve(t, missing);
  assert.equal((await post({ query: 'call atto_index_resolve\ntarget = "main"' })).status, 400);
  assert.throws(() => statSync(missing), { code: 'ENOENT' });
});
