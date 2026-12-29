// Finite abstract model of atomic decision-batch admission, not Rust refinement.
import assert from 'node:assert/strict';
const expected = ['a', 'b', 'c'];
const valid = expected.map(key => ({key, scope: true, input: true, score: true}));
const universe = [...valid, ...valid.flatMap(row => [
  {...row, scope: false}, {...row, input: false}, {...row, score: false},
]), {key: 'foreign', scope: true, input: true, score: true}];
function admit(rows, omit = '') {
  if (omit !== 'count' && rows.length !== expected.length) return false;
  const seen = new Set();
  for (const row of rows) {
    if (omit !== 'key' && !expected.includes(row.key)) return false;
    if (omit !== 'scope' && !row.scope) return false;
    if (omit !== 'input' && !row.input) return false;
    if (omit !== 'score' && !row.score) return false;
    if (omit !== 'unique' && seen.has(row.key)) return false;
    seen.add(row.key);
  }
  return true;
}
let checked = 0, accepted = 0;
const mutants = Object.fromEntries(['count','key','scope','input','score','unique'].map(k => [k,0]));
function check(rows) {
  checked++;
  // Independent oracle: the multiset of fully valid identities equals the target.
  const oracle = rows.every(r => r.scope && r.input && r.score)
    && rows.map(r => r.key).sort().join(',') === expected.join(',');
  assert.equal(admit(rows), oracle);
  if (oracle) accepted++;
  else for (const k of Object.keys(mutants)) if (admit(rows,k)) mutants[k]++;
}
function enumerate(rows, remaining) {
  check(rows);
  if (remaining) for (const row of universe) enumerate([...rows,row],remaining-1);
}
enumerate([],4);
assert.equal(accepted,6);
assert.ok(Object.values(mutants).every(n=>n>0));
// Separate preflight model: all eight independent checks must hold before invocation.
let preflightCases=0, invocations=0;
for (let mask=0;mask<256;mask++) {
  const flags=Array.from({length:8},(_,i)=>Boolean(mask & (1<<i)));
  let calls=0;
  if (flags.every(Boolean)) calls++;
  assert.equal(calls,Number(mask===255));
  preflightCases++; invocations+=calls;
}
assert.equal(invocations,1);
console.log(JSON.stringify({checked,accepted,mutants,preflightCases,invocations}));
