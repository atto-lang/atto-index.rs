import assert from 'node:assert/strict';
// Independent admission reference, no compiler or native Rust execution.
const kinds=['step','throw','raise','step','step','propagate','return'];
const events=[1,2];
const ops=['claim','discharge','transfer'];
function admit(slots,rows,pinned,partial){
  if(!pinned||!partial||slots.length>4)return false;
  let prior=-1;
  for(const s of slots){if(s<=prior||!events.includes(s))return false;prior=s;}
  if(slots.length!==events.length||slots.some((x,i)=>x!==events[i]))return false;
  prior=-1;let transfer=false;
  for(const [node,op,slot] of rows){
    if(node<=prior||slot<0||slot>=slots.length)return false;
    prior=node;
    if(op==='transfer'){if(kinds[node]!=='propagate')return false;transfer=true;}
    else if(kinds[node]!=='step')return false;
  }
  return transfer;
}
function oracle(slots,rows,pinned,partial){
  if(!pinned||!partial||slots.join(',')!=='1,2')return false;
  const keys=rows.map(r=>r[0]);
  if(keys.join(',')!==[...new Set(keys)].sort((a,b)=>a-b).join(','))return false;
  const allowed=new Set([0,3,4].flatMap(n=>['claim','discharge'].flatMap(op=>[0,1].map(s=>[n,op,s].join(':')))).concat([0,1].map(s=>[5,'transfer',s].join(':'))));
  return rows.every(r=>allowed.has(r.join(':')))&&rows.some(r=>r[0]===5);
}
const rows=[...Array(8).keys()].flatMap(n=>ops.flatMap(op=>[0,1,2].map(s=>[n,op,s])));
let checked=0,accepted=0;
for(const slots of [[],[1],[2],[1,2],[2,1],[1,1],[1,2,3],[0,2]]){
  for(const r of rows)for(const q of rows)for(const pins of [[true,true],[true,false],[false,true],[false,false]]){
    const a=admit(slots,[r,q],...pins),b=oracle(slots,[r,q],...pins);
    assert.equal(a,b);checked++;accepted+=Number(a);
  }
}
console.log(JSON.stringify({checked,accepted,rejected:checked-accepted}));
