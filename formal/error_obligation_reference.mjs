import assert from 'node:assert/strict';
// Packed transition model versus independent vector oracle. No source or compiler input.
const actions=['pass','issue','claim','wrongChannel','wrongNominal','discharge'];
function packed(bits,slot,action){
  const s=(bits>>(2*slot))&3;
  if(action==='pass')return bits;
  const next=action==='issue'&&s===0?1:action==='claim'&&s===1?2:action==='discharge'&&s===2?3:null;
  return next===null?null:(bits&~(3<<(2*slot)))|(next<<(2*slot));
}
const transitions={fresh:{issue:'pending'},pending:{claim:'claimed'},claimed:{discharge:'discharged'},discharged:{}};
const names=Object.keys(transitions);
function vector(states,slot,action){
  if(action==='pass')return states.slice();
  const value=transitions[states[slot]][action];if(value===undefined)return null;
  return states.map((s,i)=>i===slot?value:s);
}
let checks=0,admitted=0,denied=0,isolated=0;
for(let bits=0;bits<256;bits++)for(let slot=0;slot<4;slot++)for(const action of actions){
  const before=Array.from({length:4},(_,i)=>names[(bits>>(2*i))&3]);
  const a=packed(bits,slot,action),b=vector(before,slot,action);
  const encoded=b===null?null:b.reduce((v,s,i)=>v|(names.indexOf(s)<<(2*i)),0);
  assert.equal(a,encoded);checks++;
  if(a===null){denied++;continue;}admitted++;
  for(let other=0;other<4;other++)if(other!==slot){assert.equal((a>>(2*other))&3,(bits>>(2*other))&3);isolated++;}
}
let exits=0,transferCandidates=0,closedDenied=0,otherOutstanding=0;
for(let bits=0;bits<256;bits++)for(let slot=0;slot<4;slot++)for(const closed of [false,true]){
  const live=Array.from({length:4},(_,i)=>[1,2].includes((bits>>(2*i))&3));
  const count=live.filter(Boolean).length;
  const selected=live[slot];const candidate=selected&&count===1&&!closed;
  const independent= !closed && live.every((v,i)=>v===(i===slot));
  assert.equal(candidate,independent);exits++;transferCandidates+=Number(candidate);closedDenied+=Number(closed);otherOutstanding+=Number(count>Number(selected));
}
console.log(JSON.stringify({checks,admitted,denied,isolated,exits,transferCandidates,closedDenied,otherOutstanding}));
