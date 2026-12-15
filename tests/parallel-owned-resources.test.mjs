import {validOwnedSlots,parallelOwnedMove} from '../formal/parallel_owned_resources.mjs';
const need=(v,m)=>{if(!v)throw Error(m)};
const key=s=>JSON.stringify(s);
const slots=[0,1,2],loans=['none','shared','mutable'];
const options=[null,...slots.flatMap(id=>loans.map(loan=>({id,loan})))];
const states=[];
for(const a of options)for(const b of options)for(const c of options)for(const suspended of [false,true]){
 const row=[a,b,c],occupied=row.filter(v=>v!==null);
 // Independent state inventory predicate, not the implementation validator.
 const expected=new Set(occupied.map(v=>v.id)).size===occupied.length&&(!suspended||occupied.every(v=>v.loan==='none'));
 const s={suspended,slots:row};need(validOwnedSlots(s)===expected,'state admission disagreement');
 if(expected)states.push(s);
}
const edges=slots.flatMap(from=>slots.map(to=>({from,to})));
const batches=[[],...edges.map(a=>[a]),...edges.flatMap(a=>edges.map(b=>[a,b])),...edges.flatMap(a=>edges.flatMap(b=>edges.map(c=>[a,b,c])))];
function oracle(s,batch){
 if(s.suspended||batch.length===0)return null;
 // Per-slot count constraints, independent of the evaluator's source/destination sets.
 for(const slot of slots){
  const exits=batch.filter(e=>e.from===slot),entries=batch.filter(e=>e.to===slot);
  if(exits.length>1||entries.length>1)return null;
  const v=s.slots[slot];
  if(exits.length&&(!v||v.loan!=='none'||exits[0].to===slot))return null;
  if(entries.length&&v!==null&&!exits.length)return null;
 }
 return {suspended:false,slots:slots.map(d=>{
  const incoming=batch.find(e=>e.to===d);
  if(incoming)return s.slots[incoming.from];
  if(batch.some(e=>e.from===d))return null;
  return s.slots[d];
 })};
}
const inventory=s=>JSON.stringify(s.slots.filter(v=>v!==null).map(v=>[v.id,v.loan]).sort((a,b)=>a[0]-b[0]));
let accepted=0,rejected=0,mutant=0,orderChecks=0;
for(const s of states)for(const batch of batches){
 const before=key(s),expected=oracle(s,batch),actual=parallelOwnedMove(s,batch);
 need(actual.allowed===(expected!==null),'admission disagreement');
 need(key(s)===before,'input mutated');
 need(actual.evidence==='model_only'&&actual.check_elision===false,'scope');
 if(expected===null){rejected++;need(key(actual.state)===before,'rejection not atomic');}
 else{
  accepted++;
  need(key(actual.state)===key(expected),'parallel mapping disagreement');
  need(validOwnedSlots(actual.state)&&inventory(actual.state)===inventory(s),'resource inventory changed');
  const reversed=parallelOwnedMove(s,[...batch].reverse());
  need(reversed.allowed&&key(reversed.state)===key(actual.state),'batch order dependence');orderChecks++;
  const bad=s.slots.slice();for(const e of batch){bad[e.to]=bad[e.from];bad[e.from]=null;}
  if(key(bad)!==key(expected.slots))mutant++;
 }
}
const initial={suspended:false,slots:[{id:0,loan:'none'},{id:1,loan:'none'},null]};
let current=initial;
for(let i=0;i<1000;i++){
 const r=parallelOwnedMove(current,[{from:0,to:1},{from:1,to:0}]);
 need(r.allowed&&inventory(r.state)===inventory(initial),'loop conservation');current=r.state;
}
need(key(current)===key(initial),'even swap round trip');
const malformed=[null,{},[{from:0,to:3}],[{from:0,to:1,extra:true}],[{from:'0',to:1}],[null],Array(4).fill({from:0,to:2})];
for(const b of malformed){const r=parallelOwnedMove(initial,b);need(!r.allowed&&key(r.state)===key(initial),'malformed accepted');}
need(states.length===386&&batches.length===820&&accepted+rejected===states.length*batches.length&&mutant>0,'coverage');
console.log('PARALLEL_OWNED_MOVES_PASS states='+states.length+' batches='+batches.length+' transitions='+(accepted+rejected)+' accepted='+accepted+' rejected='+rejected+' order_checks='+orderChecks+' sequential_mutant_differences='+mutant+' loop_steps=1000 malformed='+malformed.length+' MODEL_ONLY');
