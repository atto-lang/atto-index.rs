'use strict';
(() => {
const $ = id => document.getElementById(id);
const TABS = ['overview', 'agents', 'server', 'query', 'controls'];
const EVERY = 2000;
const KEY = 'atto-index-token';
const state = { token: '', tab: 'overview', overview: null, agents: null, server: null, confirm: '', polling: false, busy: false, timer: 0 };

// ---- Building and updating the page -------------------------------------
// Names and paths come from outside, so text is only ever set as text.

function h(tag, attributes, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes || {})) {
    if (value !== null && value !== undefined && value !== false) element.setAttribute(name, value === true ? '' : String(value));
  }
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    element.append(typeof child === 'object' ? child : document.createTextNode(String(child)));
  }
  return element;
}

const keyOf = node => node.nodeType === 1 ? node.getAttribute('data-key') : null;

// Change only what differs, so focus, selection and open sections survive.
function patch(old, next) {
  if (old.nodeType === 3) { if (old.nodeValue !== next.nodeValue) old.nodeValue = next.nodeValue; return; }
  for (const name of old.getAttributeNames()) if (name !== 'open' && !next.hasAttribute(name)) old.removeAttribute(name);
  for (const name of next.getAttributeNames()) {
    const value = next.getAttribute(name);
    if (old.getAttribute(name) !== value) old.setAttribute(name, value);
  }
  patchChildren(old, [...next.childNodes]);
}

function patchChildren(parent, next) {
  const keyed = new Map();
  for (const node of parent.childNodes) if (keyOf(node)) keyed.set(keyOf(node), node);
  next.forEach((node, index) => {
    const here = parent.childNodes[index];
    const key = keyOf(node);
    const match = key ? keyed.get(key) : here && !keyOf(here) ? here : null;
    if (match && match.nodeType === node.nodeType && match.nodeName === node.nodeName) {
      if (match !== here) parent.insertBefore(match, here || null);
      patch(match, node);
    } else if (here && !key && !keyOf(here)) parent.replaceChild(node, here);
    else parent.insertBefore(node, here || null);
  });
  while (parent.childNodes.length > next.length) parent.removeChild(parent.childNodes[next.length]);
}

const show = (id, ...children) => patchChildren($(id), children.flat(Infinity).filter(Boolean));

// ---- Words and numbers ---------------------------------------------------

const count = n => Number(n || 0).toLocaleString('en-US');
const plural = (n, one, many = one + 's') => count(n) + ' ' + (n === 1 ? one : many);

function size(bytes) {
  const units = ['B', 'KB', 'MB', 'GB'];
  let n = Number(bytes || 0), i = 0;
  while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; }
  return (i && n < 10 ? n.toFixed(1) : Math.round(n)) + ' ' + units[i];
}

const took = ms => ms === null || ms === undefined ? '–' : ms < 1 ? 'under 1 ms' : ms < 1000 ? ms + ' ms' : (ms / 1000).toFixed(1) + ' s';

function span(ms) {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return s + ' s';
  if (s < 3600) return Math.floor(s / 60) + ' min';
  if (s < 86400) return Math.floor(s / 3600) + ' h ' + Math.floor(s % 3600 / 60) + ' min';
  return plural(Math.floor(s / 86400), 'day');
}
const ago = (at, now) => now - at < 2000 ? 'just now' : span(now - at) + ' ago';

// ---- Talking to the server -----------------------------------------------

async function post(path, value) {
  const r = await fetch(path, {
    method: 'POST', body: JSON.stringify(value),
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + state.token },
    credentials: 'omit', cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(10000)
  });
  let data = null;
  try { data = await r.json(); } catch (_) { /* The transport answers in plain text. */ }
  if (r.status === 403 && !data) { signOut('That token was not accepted. Use the newest link from your terminal.'); throw Error('Not signed in'); }
  if (!r.ok) throw Error(data && typeof data.error === 'string' ? data.error : 'HTTP ' + r.status);
  return data;
}

function setStatus(text, kind) { const s = $('status'); if (s.textContent !== text) s.textContent = text; s.setAttribute('class', 'pill ' + kind); }
let noticeTimer = 0;
// Good news goes away by itself; an error stays until the next action.
function notice(text, bad) { clearTimeout(noticeTimer); const n = $('notice'); n.textContent = text; n.setAttribute('class', 'notice' + (bad ? ' bad' : '')); if (text && !bad) noticeTimer = setTimeout(() => notice(''), 5000); }

function signOut(message, keep) {
  state.token = '';
  clearTimeout(state.timer);
  if (!keep) try { sessionStorage.removeItem(KEY); } catch (_) { /* Storage can be turned off. */ }
  $('console').hidden = true;
  $('signin').hidden = false;
  $('signin-error').textContent = message || '';
  $('connect').disabled = false;
  setStatus('Not connected', '');
}

async function signIn(token) {
  state.token = token;
  // Before the first request, so that reloading at once does not lose it.
  try { sessionStorage.setItem(KEY, token); } catch (_) { /* The console still works until the page closes. */ }
  $('token').value = '';
  $('signin-error').textContent = '';
  $('connect').disabled = true;
  setStatus('Connecting', '');
  try {
    const schema = await post('/api/schema', null);
    $('preset').replaceChildren(...(schema.examples || []).map(e => { const o = h('option', null, e.label); o.value = e.query; return o; }));
    if (!$('query').value && schema.examples && schema.examples.length) $('query').value = schema.examples[0].query;
    $('signin').hidden = true;
    $('console').hidden = false;
    $('connect').disabled = false;
    post('/api/server', null).then(v => { state.server = v; drawServer(); drawAgents(); }).catch(e => notice('The tool list did not load: ' + e.message, true));
    await poll();
  } catch (e) {
    if (state.token) signOut('The console did not answer. Is it still running? Reload this page to try again.', true);
  }
}

async function poll() {
  clearTimeout(state.timer);
  if (!state.token) return;
  if (!state.polling && !document.hidden) {
    state.polling = true;
    try {
      const [overview, agents] = await Promise.all([post('/api/overview', null), post('/api/agents', null).catch(e => ({ error: e.message, sessions: [], live: 0 }))]);
      if (!state.token) return;
      state.overview = overview;
      state.agents = agents;
      setStatus('Live', 'good');
      drawOverview(); drawAgents(); drawControls();
    } catch (_) {
      if (state.token) setStatus('Not answering. Trying again', 'bad');
    } finally { state.polling = false; }
  }
  if (state.token) { clearTimeout(state.timer); state.timer = setTimeout(poll, EVERY); }
}

// ---- Overview --------------------------------------------------------------

const banner = (kind, title, ...text) => h('section', { class: 'banner ' + kind }, h('h2', null, title), text.map(t => t && (typeof t === 'string' ? h('p', null, t) : t)));
const tile = (label, value, note, kind) => h('div', { class: 'tile ' + (kind || '') }, h('dt', null, label), h('dd', null, value), note && h('dd', { class: 'note' }, note));
const fact = (label, value, mono) => h('div', null, h('dt', null, label), h('dd', mono ? { class: 'mono' } : null, value));

function fileList(title, group) {
  if (!group || !group.count) return null;
  return h('div', { class: 'files' }, h('h3', null, title), h('ul', null, group.files.map(f => h('li', { class: 'mono' }, f))),
    group.count > group.files.length && h('p', null, 'and ' + plural(group.count - group.files.length, 'more file')));
}

function health(v) {
  const { index, freshness: f } = v;
  if (!index.exists) return banner('info', 'There is no index yet', v.control.refresh_reason ? 'Run atto-index update in your workspace. This page will notice.' : 'Open Controls and press Refresh index.');
  if (index.error) return banner('bad', 'The index cannot be read', index.error);
  if (f.state === 'fresh') return banner('good', 'The index matches your files', 'Checked ' + ago(f.checked_ms, v.now_ms) + '.');
  if (f.state === 'changed') {
    const n = f.changed.count + f.new.count + f.deleted.count;
    return banner('warn', plural(n, 'file') + ' changed since the last update', 'Answers about ' + (n === 1 ? 'this file' : 'these files') + ' may be out of date until you refresh the index.',
      fileList('Changed', f.changed), fileList('New', f.new), fileList('Deleted', f.deleted));
  }
  if (f.state === 'checking') return banner('info', 'Comparing the index with your files');
  return banner('info', 'It is not known whether the index is up to date', f.reason);
}

const STATES = { connected: ['good', 'Connected'], idle: ['warn', 'Idle'], gone: ['', 'Gone'] };
const pill = s => { const [kind, text] = STATES[s.state] || STATES.gone; return h('span', { class: 'pill ' + kind }, text); };
const sessions = () => (state.agents && state.agents.sessions) || [];
const who = s => s.client || 'Unnamed client';

function callRow(call, now, from) {
  return h('li', null, h('span', { class: 'mono tool' }, call.tool), from && h('span', { class: 'from' }, from),
    h('span', { class: 'meta' }, call.ok ? 'ok' : h('strong', { class: 'error' }, 'error'), ' · ', took(call.duration_ms), ' · ', size(call.reply_bytes), ' · ', ago(call.started_ms, now)));
}

function drawOverview() {
  const v = state.overview, i = v.index, now = v.now_ms;
  if ($('workspace').textContent !== (v.workspace || v.database)) $('workspace').textContent = v.workspace || v.database;
  const live = sessions().filter(s => s.state !== 'gone');
  const latest = sessions().flatMap(s => s.recent_calls.map(c => [c, who(s)])).sort((a, b) => b[0].started_ms - a[0].started_ms).slice(0, 8);
  const readable = i.exists && !i.error;
  show('panel-overview', health(v),
    readable && h('dl', { class: 'tiles' }, tile('Files', count(i.units), plural(i.lines, 'line')), tile('Functions', count(i.functions)),
      tile('Calls', count(i.calls), 'who calls what'), tile('Value flows', count(i.flows), 'where values go'),
      tile('Rejected files', count(i.rejected_units), i.rejected_units ? 'refused by the compiler' : 'none', i.rejected_units ? 'bad' : ''), tile('Database', size(i.size_bytes))),
    h('div', { class: 'columns' },
      h('section', { class: 'card' }, h('h2', null, 'Agents'),
        live.length ? h('ul', { class: 'plain' }, live.slice(0, 6).map(s => h('li', null, h('span', { class: 'client' }, who(s)), pill(s), h('span', { class: 'meta' }, plural(s.calls, 'call')))))
          : h('p', { class: 'empty' }, 'No agent is connected. Open MCP server to see how to connect one.')),
      h('section', { class: 'card' }, h('h2', null, 'Latest tool calls'),
        latest.length ? h('ul', { class: 'calls' }, latest.map(([c, from]) => callRow(c, now, from))) : h('p', { class: 'empty' }, 'Calls appear here as agents make them.'))),
    readable && i.rejected.length > 0 && h('section', { class: 'card' }, h('h2', null, 'Rejected files'), h('p', null, 'The compiler refused these files, so the index knows little about them.'),
      h('ul', { class: 'plain stack' }, i.rejected.map(r => h('li', null, h('span', { class: 'mono' }, r.file + (r.line ? ':' + r.line : '')), h('span', { class: 'meta' }, [r.code, r.message].filter(Boolean).join(': ') || 'No reason was recorded.')))),
      i.rejected_units > i.rejected.length && h('p', null, 'and ' + plural(i.rejected_units - i.rejected.length, 'more file'))),
    h('section', { class: 'card' }, h('h2', null, 'Details'), h('dl', { class: 'facts' },
      fact('Workspace', v.workspace || 'Not given. Start the console with --root.', v.workspace), fact('Database', v.database, true),
      readable && [fact('Last written', i.written_ms ? ago(i.written_ms, now) : 'unknown'), fact('Generation', count(i.generation) + ' (goes up with each change)'),
        fact(i.compilers.length === 1 ? 'Compiler' : 'Compilers', i.compilers.length ? i.compilers.map(c => c.name + ' ' + c.version + ' (' + plural(c.files, 'file') + ')').join(', ') : 'none yet')],
      fact('AttoIndex', v.version))));
}

// ---- Agents ----------------------------------------------------------------

const GONE = { closed: 'Closed by the client', disconnected: 'Disconnected from this console', failed: 'Stopped after a transport error', process_ended: 'The process ended without closing the session', no_heartbeat: 'Stopped reporting' };

function sessionCard(s, now) {
  const end = s.ended_ms || s.last_seen_ms;
  const numbers = h('dl', { class: 'tiles small' }, tile('Calls', count(s.calls)), tile('Errors', count(s.errors), null, s.errors ? 'bad' : ''), tile('Typical time', took(s.median_ms)), tile('Slowest', s.calls ? took(s.slowest_ms) : '–'), tile('Sent', size(s.reply_bytes)));
  const origin = h('p', { class: 'meta' }, 'Process ', h('span', { class: 'mono' }, s.pid), ' · MCP ' + s.protocol, s.auto_refresh && [' ', h('span', { class: 'tag' }, 'updates the index')], s.pr_analysis && [' ', h('span', { class: 'tag' }, 'may run Git')]);
  const calls = h('ul', { class: 'calls' }, s.recent_calls.map(c => callRow(c, now)));
  if (s.state === 'gone') {
    return h('article', { class: 'card earlier', 'data-key': s.id }, h('details', null,
      h('summary', null, who(s), ' ', h('small', null, s.version), pill(s), h('span', { class: 'meta' }, plural(s.calls, 'call') + ' · ' + ago(end, now))),
      h('p', { class: 'meta' }, (GONE[s.gone_reason] || 'Gone') + '. It was connected for ' + span(end - s.started_ms) + '.'), numbers, origin, calls));
  }
  const sure = state.confirm === s.id;
  const allowed = Boolean(state.overview && state.overview.control.allowed);
  return h('article', { class: 'card', 'data-key': s.id },
    h('div', { class: 'agent-head' }, h('div', { class: 'agent-name' }, h('h3', null, who(s), ' ', h('small', null, s.version)), pill(s)),
      s.disconnect_requested ? h('p', { class: 'meta' }, 'Will stop at its next request')
        : h('button', { type: 'button', class: sure ? 'danger' : '', 'data-action': 'disconnect', 'data-id': s.id, disabled: !allowed, 'aria-label': (sure ? 'Press again to disconnect ' : 'Disconnect ') + who(s) + ', process ' + s.pid }, sure ? 'Press again to disconnect' : 'Disconnect')),
    h('p', { class: 'meta' }, 'Connected for ' + span(now - s.started_ms) + '. Last request ' + ago(s.last_request_ms, now) + '.'),
    numbers, origin, s.recent_calls.length > 0 && h('details', null, h('summary', null, s.calls > s.recent_calls.length ? 'Show the last ' + s.recent_calls.length + ' calls' : 'Show calls'), calls));
}

function drawAgents() {
  const a = state.agents;
  if (!a) return;
  const badge = $('live-count');
  badge.hidden = !a.live;
  if (badge.textContent !== String(a.live)) badge.textContent = String(a.live);
  // Oldest first, so a new agent never moves the button under your pointer.
  const live = a.sessions.filter(s => s.state !== 'gone').sort((x, y) => x.started_ms - y.started_ms);
  const gone = a.sessions.filter(s => s.state === 'gone').sort((x, y) => (y.ended_ms || y.last_seen_ms) - (x.ended_ms || x.last_seen_ms));
  const control = state.overview && state.overview.control;
  show('panel-agents',
    a.error && banner('bad', 'The agent list cannot be read', a.error),
    h('div', { class: 'heading' }, h('h2', null, 'Connected now'), h('p', null, 'An agent is idle after two minutes without a request.' + (control && !control.allowed && live.length ? ' ' + control.reason : ''))),
    live.length ? live.map(s => sessionCard(s, a.now_ms)) : !a.error && h('section', { class: 'card empty', 'data-key': 'none' }, h('h3', null, 'No agent is connected'), h('p', null, 'Add AttoIndex to your coding agent. It appears here a moment after it starts.'), h('button', { type: 'button', class: 'primary', 'data-action': 'go', 'data-tab': 'server' }, 'Show how to connect')),
    gone.length > 0 && h('div', { class: 'heading', 'data-key': 'earlier' }, h('h2', null, 'Earlier')), gone.map(s => sessionCard(s, a.now_ms)),
    h('p', { class: 'fine', 'data-key': 'privacy' }, 'While an agent is connected, AttoIndex records its name and the name, time, result and size of each tool call, and deletes them when it leaves. It never records what was asked or answered. To keep earlier agents for 14 days, start their server with --agent-history. One started with --no-agent-log is not listed. Clients choose their own names, so a name is not proof of who it is.'));
}

// ---- MCP server ------------------------------------------------------------

function drawServer() {
  const v = state.server;
  if (!v) return;
  $('refreshing-row').hidden = !v.setup_refreshing;
  const setup = ($('refreshing').checked && v.setup_refreshing) || v.setup;
  $('setup-claude').textContent = setup.claude;
  $('setup-json').textContent = setup.json;
  const wanted = $('tool-filter').value.trim().toLowerCase();
  const found = v.tools.filter(t => !wanted || (t.name + ' ' + t.description).toLowerCase().includes(wanted));
  $('tool-count').textContent = wanted ? found.length + ' of ' + v.tools.length : String(v.tools.length);
  show('tools', found.length ? h('ul', { class: 'tools' }, found.map(t => h('li', { 'data-key': t.name }, h('h3', { class: 'mono' }, t.name, ' ', t.needs_allow_pr ? h('span', { class: 'tag warn' }, 'needs --allow-pr') : h('span', { class: 'tag good' }, 'read-only')),
    h('p', null, t.description), t.arguments.length > 0 && h('p', { class: 'meta' }, 'Takes ', t.arguments.map((a, n) => [n ? ', ' : '', h('code', null, a), (t.required || []).includes(a) ? '' : ' (optional)'])))))
    : h('p', { class: 'empty' }, 'No tool matches. Try a shorter word.'));
}

// ---- Query -----------------------------------------------------------------

async function run() {
  if (state.busy || !state.token) return;
  state.busy = true;
  $('run').disabled = true;
  $('summary').textContent = 'Running';
  try {
    const begun = Date.now();
    const v = await post('/api/query', $('query').value);
    $('result').textContent = JSON.stringify(v.data, null, 2);
    $('summary').textContent = 'Done in ' + took(Date.now() - begun) + '.';
  } catch (e) {
    $('result').textContent = '';
    $('summary').textContent = 'The query failed: ' + e.message;
  } finally { state.busy = false; $('run').disabled = false; }
}

// ---- Controls --------------------------------------------------------------

function jobCard(v) {
  const j = v.job;
  if (!j) return h('p', { class: 'empty' }, 'Nothing has run since the console started.');
  const title = j.all ? 'Full refresh' : 'Refresh';
  if (j.state === 'running') {
    const known = j.to_compile > 0;
    return [h('h3', null, title + ' is running'), h('progress', { max: known ? j.to_compile : null, value: known ? j.compiled : null, 'aria-label': title }),
      h('p', null, (!known ? 'Reading your files' : j.compiled < j.to_compile ? count(j.compiled) + ' of ' + plural(j.to_compile, 'file') + ' compiled' : 'Saving the index') + '. ' + span(v.now_ms - j.started_ms) + ' so far.')];
  }
  if (j.state === 'failed') return [h('h3', { class: 'error' }, title + ' failed'), h('p', null, 'The index was left as it was. Finished ' + ago(j.finished_ms, v.now_ms) + '.'), h('pre', null, j.error)];
  const r = j.result;
  return [h('h3', null, title + ' finished in ' + took(r.elapsed_ms)), h('p', null, 'Finished ' + ago(j.finished_ms, v.now_ms) + '.'),
    h('dl', { class: 'tiles small' }, tile('Files checked', count(r.scanned)), tile('Compiled', count(r.reindexed)), tile('Already current', count(r.unchanged)), tile('Removed', count(r.removed)), r.declined > 0 && tile('Not compiled', count(r.declined), 'stored from source only'))];
}

function drawControls() {
  const v = state.overview, c = v.control;
  const off = c.refresh_reason !== null || Boolean(v.job && v.job.state === 'running');
  const button = (kind, text, primary) => h('button', { type: 'button', class: primary ? 'primary' : '', 'data-action': 'refresh', 'data-kind': kind, disabled: off, 'aria-describedby': kind + '-help' }, text);
  show('panel-controls',
    !c.allowed && banner('info', 'Controls are off', 'This console can only look. To refresh the index or disconnect agents from here, stop it and start it again with this flag:', h('pre', null, 'atto-index serve --allow-control')),
    c.allowed && c.refresh_reason && banner('info', 'Refreshing is off', c.refresh_reason),
    h('section', { class: 'card' }, h('h2', null, 'Refresh the index'), h('p', null, 'Runs the compiler you started the console with: ', h('code', null, c.compiler), '.'),
      h('div', { class: 'choices' }, h('div', null, button('changed', 'Refresh index', true), h('p', { id: 'changed-help' }, 'Compiles only files that changed. This is atto-index update.')),
        h('div', null, button('all', 'Force full refresh'), h('p', { id: 'all-help' }, 'Compiles every file again. This is atto-index update --force.')))),
    h('section', { class: 'card', 'aria-live': 'polite' }, h('h2', null, 'Last run'), jobCard(v)),
    h('section', { class: 'card' }, h('h2', null, 'Disconnect an agent'), h('p', null, 'Open Agents and press Disconnect. The agent gets an error at its next request and its server stops. The client may start a new one.'), h('button', { type: 'button', 'data-action': 'go', 'data-tab': 'agents' }, 'Show agents')));
}

// ---- Actions ---------------------------------------------------------------

function open(tab, focus) {
  state.tab = tab;
  for (const name of TABS) {
    const button = $('tab-' + name), on = name === tab;
    button.setAttribute('aria-selected', String(on));
    button.setAttribute('tabindex', on ? '0' : '-1');
    $('panel-' + name).hidden = !on;
    if (on && focus) button.focus();
  }
  notice('');
  history.replaceState(null, '', '#' + tab);
}

async function copy(id) {
  try { await navigator.clipboard.writeText($(id).textContent); notice('Copied.'); }
  catch (_) { getSelection().selectAllChildren($(id)); notice('Selected. Press Ctrl or Cmd + C to copy.'); }
}

async function act(button) {
  const { action, id, kind, tab } = button.dataset;
  if (action === 'go') return open(tab, true);
  if (action === 'disconnect' && state.confirm !== id) {
    state.confirm = id;
    setTimeout(() => { if (state.confirm === id) { state.confirm = ''; drawAgents(); } }, 5000);
    return drawAgents();
  }
  try {
    if (action === 'disconnect') { state.confirm = ''; await post('/api/disconnect', id); notice('The agent will stop at its next request.'); }
    if (action === 'refresh') { await post('/api/refresh', kind); notice('The refresh has started.'); }
  } catch (e) { notice(e.message, true); }
  return poll();
}

document.addEventListener('click', event => {
  const button = event.target.closest('button');
  if (!button || button.disabled) return;
  if (button.dataset.copy) copy(button.dataset.copy);
  else if (button.dataset.action) act(button);
});
for (const [index, name] of TABS.entries()) {
  $('tab-' + name).addEventListener('click', () => open(name));
  $('tab-' + name).addEventListener('keydown', event => {
    const to = { ArrowRight: index + 1, ArrowLeft: index + TABS.length - 1, Home: 0, End: TABS.length - 1 }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    open(TABS[to % TABS.length], true);
  });
}
$('signin-form').addEventListener('submit', event => { event.preventDefault(); const token = $('token').value.trim(); if (token) signIn(token); });
$('run').addEventListener('click', run);
$('preset').addEventListener('change', () => { $('query').value = $('preset').value; });
$('query').addEventListener('keydown', event => { if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') { event.preventDefault(); run(); } });
$('refreshing').addEventListener('change', drawServer);
$('tool-filter').addEventListener('input', drawServer);
document.addEventListener('visibilitychange', () => { if (!document.hidden) poll(); });

// The link carries the token after "#". Take it out of the address at once.
function start() {
  const fragment = location.hash.slice(1);
  let token = new URLSearchParams(fragment).get('token') || '';
  open(TABS.includes(fragment) ? fragment : state.tab);
  try { token = token || sessionStorage.getItem(KEY) || ''; } catch (_) { /* Storage can be turned off. */ }
  if (token) signIn(token);
  else if (!state.token) $('token').focus();
}
addEventListener('hashchange', () => { const f = location.hash.slice(1); if (f.startsWith('token=')) start(); else if (TABS.includes(f)) open(f); });
start();
})();
