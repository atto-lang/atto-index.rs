'use strict';
// The console's script against a small stand-in for the browser: request shape,
// token handling, untrusted text and the disabled controls. tests/e2e-web runs
// the same page in real browsers.
const assert = require('node:assert/strict'), vm = require('node:vm'), fs = require('node:fs'), path = require('node:path');
const script = fs.readFileSync(path.join(__dirname, '../src/web/app.js'), 'utf8');
const page = fs.readFileSync(path.join(__dirname, '../src/web/index.html'), 'utf8');

class Node {
  constructor(name, text) { this.nodeName = name; this.nodeType = text === undefined ? 1 : 3; this.nodeValue = text ?? null; this.childNodes = []; this.attributes = new Map(); this.listeners = {}; this.value = ''; this.checked = false; }
  get textContent() { return this.nodeType === 3 ? this.nodeValue : this.childNodes.map(c => c.textContent).join(''); }
  set textContent(text) { this.childNodes = text === '' ? [] : [new Node('#text', String(text))]; }
  set innerHTML(_) { throw Error('unsafe DOM sink'); }
  get hidden() { return this.attributes.has('hidden'); }
  set hidden(on) { on ? this.attributes.set('hidden', '') : this.attributes.delete('hidden'); }
  get disabled() { return this.attributes.has('disabled'); }
  set disabled(on) { on ? this.attributes.set('disabled', '') : this.attributes.delete('disabled'); }
  get dataset() { return Object.fromEntries([...this.attributes].filter(([k]) => k.startsWith('data-')).map(([k, v]) => [k.slice(5), v])); }
  getAttribute(k) { return this.attributes.get(k) ?? null; }
  setAttribute(k, v) { assert.ok(!/^on/i.test(k) && k !== 'style', 'inline handlers and styles are not allowed: ' + k); this.attributes.set(k, String(v)); }
  removeAttribute(k) { this.attributes.delete(k); }
  hasAttribute(k) { return this.attributes.has(k); }
  getAttributeNames() { return [...this.attributes.keys()]; }
  append(...kids) { this.childNodes.push(...kids); }
  replaceChildren(...kids) { this.childNodes = kids; }
  insertBefore(node, before) { this.childNodes = this.childNodes.filter(c => c !== node); const at = before ? this.childNodes.indexOf(before) : -1; this.childNodes.splice(at < 0 ? this.childNodes.length : at, 0, node); }
  removeChild(node) { this.childNodes = this.childNodes.filter(c => c !== node); }
  replaceChild(node, old) { this.childNodes[this.childNodes.indexOf(old)] = node; }
  addEventListener(k, v) { this.listeners[k] = v; }
  closest(name) { return this.nodeName === name ? this : null; }
  focus() { document.activeElement = this; }
  find(test) { return test(this) ? this : this.childNodes.map(c => c.find(test)).find(Boolean); }
}
const ids = Object.fromEntries([...page.matchAll(/ id="([^"]+)"/g)].map(([, id]) => [id, new Node('div')]));
const document = { hidden: false, listeners: {}, getElementById: id => { assert.ok(ids[id], 'no element ' + id); return ids[id]; }, createElement: tag => new Node(tag), createTextNode: text => new Node('#text', text), addEventListener(k, v) { this.listeners[k] = v; } };

const evil = '<img src=x onerror=alert(1)>', token = 'x'.repeat(40), id = 'a'.repeat(32);
let status = 200, allowed = false, state = 'connected', call = 0;
const calls = [];
const answers = {
  '/api/schema': () => ({ examples: [{ label: evil, query: 'FROM coverage.maps LIMIT 30' }] }),
  '/api/query': () => ({ data: [{ source: evil }] }),
  '/api/server': () => ({ tools: [{ name: 'atto_index_callers', description: evil, arguments: ['target'], required: ['target'], needs_allow_pr: false }, { name: 'atto_index_pr', description: 'x', arguments: [], required: [], needs_allow_pr: true }], setup: { claude: 'claude mcp add', json: '{}' }, setup_refreshing: null }),
  '/api/agents': () => ({ now_ms: 9000, live: state === 'gone' ? 0 : 1, sessions: [{ id, pid: 7, state, client: evil, version: '1', protocol: 'p', started_ms: 1000, last_seen_ms: 8000, last_request_ms: 8000, calls: call, errors: 0, slowest_ms: 2, median_ms: 1, reply_bytes: 5, recent_calls: [] }] }),
  '/api/overview': () => ({ now_ms: 9000, version: '0', workspace: '/w', database: '/w/db', index: { exists: false }, freshness: { state: 'unknown' }, control: { allowed, reason: allowed ? null : 'Controls are off.', refresh_reason: allowed ? null : 'Controls are off.', compiler: 'attoc' }, job: null }),
  '/api/disconnect': () => ({ asked: true }), '/api/refresh': () => ({ job: 1 })
};
const stored = new Map(), timers = [];
const location = { hash: '#token=' + token };
const context = {
  AbortSignal, URLSearchParams, document, location, clearTimeout() {}, setTimeout(f, ms) { timers.push([f, ms]); return timers.length; },
  addEventListener() {}, navigator: {}, history: { replaceState: (_, __, to) => { location.hash = to; } },
  sessionStorage: { getItem: k => stored.get(k) ?? null, setItem: (k, v) => stored.set(k, v), removeItem: k => stored.delete(k) },
  fetch: async (url, options) => { calls.push({ url, options }); return { ok: status === 200, status, json: async () => { if (status === 403) throw Error('plain text'); return answers[url](); } }; }
};
const settle = () => new Promise(resolve => setImmediate(resolve));
const next = async () => { timers.filter(t => t[1] === 2000).at(-1)[0](); await settle(); };
const press = async button => { document.listeners.click({ target: button }); await settle(); };
const disconnect = () => ids['panel-agents'].find(n => n.dataset.action === 'disconnect');

(async () => {
  vm.runInNewContext(script, context);
  await settle();
  // The token leaves the address bar and is used for every request.
  assert.equal(location.hash, '#overview');
  assert.equal([...stored.values()][0], token);
  assert.ok(ids.signin.hidden && !ids.console.hidden);
  for (const { options: o } of calls) {
    assert.equal(o.method, 'POST'); assert.equal(o.headers.Authorization, 'Bearer ' + token);
    assert.equal(o.credentials, 'omit'); assert.equal(o.redirect, 'error'); assert.ok(o.signal);
  }
  // Text from outside stays text.
  assert.equal(ids.preset.childNodes[0].textContent, evil);
  assert.match(ids.tools.textContent, /onerror/);
  assert.match(ids['panel-agents'].textContent, /onerror/);
  assert.match(ids.tools.textContent, /read-only.*needs --allow-pr/s);
  await ids.run.listeners.click();
  assert.match(ids.result.textContent, /onerror/);
  assert.equal(JSON.parse(calls.at(-1).options.body), 'FROM coverage.maps LIMIT 30');
  // Without permission the controls are shown, disabled and explained.
  assert.ok(disconnect().disabled);
  const refresh = () => ids['panel-controls'].find(n => n.dataset.action === 'refresh');
  assert.ok(refresh().disabled);
  assert.match(ids['panel-controls'].textContent, /--allow-control/);
  let before = calls.length;
  await press(disconnect());
  assert.equal(calls.length, before);
  // A redraw changes the text but keeps the element, so focus stays.
  allowed = true;
  const kept = disconnect();
  call = 3;
  await next();
  assert.equal(disconnect(), kept);
  assert.ok(!kept.disabled);
  // Disconnecting takes two presses.
  before = calls.length;
  await press(kept);
  assert.equal(calls.length, before);
  assert.match(kept.textContent, /again/);
  await press(kept);
  assert.equal(calls[before].url, '/api/disconnect');
  assert.equal(JSON.parse(calls[before].options.body), id);
  await press(refresh());
  assert.ok(calls.some(c => c.url === '/api/refresh' && c.options.body === '"changed"'));
  state = 'gone';
  await next();
  assert.equal(disconnect(), undefined);
  assert.ok(ids['live-count'].hidden);
  // A refused token is forgotten and nothing more is sent.
  status = 403;
  await next();
  assert.equal(stored.size, 0);
  assert.ok(ids.console.hidden && !ids.signin.hidden);
  before = calls.length;
  await ids.run.listeners.click();
  await next();
  assert.equal(calls.length, before);
  // Pasting a token works too.
  status = 200;
  ids.token.value = ' ' + 'y'.repeat(40) + ' ';
  ids['signin-form'].listeners.submit({ preventDefault() {} });
  await settle();
  assert.equal(ids.token.value, '');
  assert.equal(calls.at(-1).options.headers.Authorization, 'Bearer ' + 'y'.repeat(40));
  assert.ok(!ids.console.hidden);
  console.log('Browser asset: request shape, token handling, untrusted text, gated controls, stable redraw and sign-out passed.');
})().catch(e => { console.error(e); process.exitCode = 1; });
