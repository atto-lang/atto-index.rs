// Bounded, closed-world reference for parallel moves of unique owned resources.
// Three slots, three resource identities, one coarse loan state per resource.
// No allocator, reborrow, destruction or production SSA correspondence.
const isSlot=x=>Number.isInteger(x)&&x>=0&&x<3;
const exact=(x,ks)=>x!==null&&typeof x==='object'&&!Array.isArray(x)&&Object.keys(x).length===ks.length&&ks.every(k=>Object.hasOwn(x,k));
export function validOwnedSlots(s){
 if(!exact(s,['slots','suspended'])||typeof s.suspended!=='boolean'||!Array.isArray(s.slots)||s.slots.length!==3)return false;
 const ids=new Set();
 for(const v of s.slots){
  if(v===null)continue;
  if(!exact(v,['id','loan'])||!isSlot(v.id)||ids.has(v.id)||!['none','shared','mutable'].includes(v.loan)||(s.suspended&&v.loan!=='none'))return false;
  ids.add(v.id);
 }
 return true;
}
const clone=s=>({suspended:s.suspended,slots:s.slots.map(v=>v===null?null:{...v})});
export function parallelOwnedMove(s,moves){
 if(!validOwnedSlots(s))throw Error('parallel ownership: invalid initial state');
 const reject=reason=>({allowed:false,reason,state:clone(s),evidence:'model_only',check_elision:false});
 if(s.suspended)return reject('suspended');
 if(!Array.isArray(moves)||moves.length<1||moves.length>3)return reject('batch arity');
 const from=new Set(),to=new Set();
 for(const e of moves){
  if(!exact(e,['from','to'])||!isSlot(e.from)||!isSlot(e.to)||e.from===e.to)return reject('invalid move');
  if(from.has(e.from)||to.has(e.to))return reject('noninjective move');
  from.add(e.from);to.add(e.to);
  const v=s.slots[e.from];
  if(v===null||v.loan!=='none')return reject('source unavailable');
 }
 for(const d of to)if(s.slots[d]!==null&&!from.has(d))return reject('occupied destination');
 // Capture the entire batch before clearing or writing any destination.
 const captured=moves.map(e=>({to:e.to,value:{...s.slots[e.from]}}));
 const out=clone(s);
 for(const i of from)out.slots[i]=null;
 for(const e of captured)out.slots[e.to]=e.value;
 if(!validOwnedSlots(out))throw Error('parallel ownership: invariant violation');
 return {allowed:true,reason:null,state:out,evidence:'model_only',check_elision:false};
}
