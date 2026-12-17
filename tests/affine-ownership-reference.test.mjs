import {validOwnership,ownershipStep} from '../formal/affine_ownership_reference.mjs';
const need=(ok,m)=>{if(!ok)throw Error(m)};
const key=s=>JSON.stringify(s);
const events=[];
for(const owner of ['A','B','X']){
 for(const op of ['drop','read','write'])events.push({op,owner});
 for(const to of ['A','B','X'])events.push({op:'move',owner,to});
 for(const token of [0,1,2])for(const op of ['borrow_shared','borrow_mutable'])events.push({op,owner,token});
}
for(const token of [0,1,2])for(const op of ['loan_read','loan_write','release'])events.push({op,token});
for(const op of ['suspend','resume','unknown'])events.push({op});
const states=[];
for(const owner of ['A','B',null])for(const destroyed of [false,true])for(const a of ['none','shared','mutable'])for(const b of ['none','shared','mutable'])for(const suspended of [false,true])states.push({owner,destroyed,loans:[a,b],suspended});
const valid=states.filter(validOwnership),invalid=states.filter(s=>!validOwnership(s));
const initial={owner:'A',destroyed:false,loans:['none','none'],suspended:false};
let accepted=0,rejected=0;
const visited=new Set([key(initial)]),queue=[initial];
for(let i=0;i<queue.length;i++){
 const s=queue[i];
 for(const e of events){
  const before=key(s),r=ownershipStep(s,e),out=r.state;
  need(key(s)===before&&validOwnership(out),'input mutation or invalid successor');
  need(r.check_elision===false&&r.evidence==='model_only','scope');
  if(r.allowed){
   accepted++;
   if(s.destroyed)need(out.destroyed&&out.owner===null,'resurrection');
   if(e.op==='move')need(out.owner===e.to&&!out.destroyed&&s.loans.every(x=>x==='none'),'move conservation');
   if(e.op==='drop')need(!s.destroyed&&out.destroyed&&out.owner===null,'exact drop');
   if(e.op==='borrow_mutable')need(out.loans.filter(x=>x!=='none').length===1,'exclusive loan');
   if(e.op==='suspend')need(out.loans.every(x=>x==='none'),'live loan across suspension');
   if(!visited.has(key(out))){visited.add(key(out));queue.push(out);}
  }else{rejected++;need(key(out)===before,'rejection not atomic');}
 }
}
need(visited.size===valid.length&&valid.every(s=>visited.has(key(s))),'reachable state closure');
for(const s of invalid){let threw=false;try{ownershipStep(s,{op:'resume'})}catch{threw=true}need(threw,'invalid input accepted');}
const shared=ownershipStep(initial,{op:'borrow_shared',owner:'A',token:0}).state;
const mutable=ownershipStep(initial,{op:'borrow_mutable',owner:'A',token:0}).state;
const moved=ownershipStep(initial,{op:'move',owner:'A',to:'B'}).state;
const dropped=ownershipStep(initial,{op:'drop',owner:'A'}).state;
const suspended=ownershipStep(initial,{op:'suspend'}).state;
const negatives=[
 [shared,{op:'borrow_mutable',owner:'A',token:1}],
 [shared,{op:'move',owner:'A',to:'B'}],
 [shared,{op:'drop',owner:'A'}],
 [shared,{op:'write',owner:'A'}],
 [shared,{op:'suspend'}],
 [shared,{op:'loan_write',token:0}],
 [mutable,{op:'borrow_shared',owner:'A',token:1}],
 [mutable,{op:'read',owner:'A'}],
 [mutable,{op:'borrow_mutable',owner:'A',token:1}],
 [moved,{op:'read',owner:'A'}],
 [moved,{op:'drop',owner:'A'}],
 [dropped,{op:'drop',owner:'A'}],
 [dropped,{op:'borrow_shared',owner:'A',token:0}],
 [suspended,{op:'read',owner:'A'}],
 [suspended,{op:'move',owner:'A',to:'B'}],
 [initial,{op:'release',token:0}]
];
for(const [s,e] of negatives)need(!ownershipStep(s,e).allowed,'bad operation admitted');
const positives=[
 [shared,{op:'borrow_shared',owner:'A',token:1}],
 [shared,{op:'read',owner:'A'}],
 [shared,{op:'loan_read',token:0}],
 [mutable,{op:'loan_write',token:0}],
 [mutable,{op:'release',token:0}],
 [moved,{op:'read',owner:'B'}],
 [suspended,{op:'resume'}]
];
for(const [s,e] of positives)need(ownershipStep(s,e).allowed,'valid operation rejected');
console.log('AFFINE_OWNERSHIP_REFERENCE_PASS states='+visited.size+' transitions='+(accepted+rejected)+' accepted='+accepted+' rejected='+rejected+' invalid_states='+invalid.length+' explicit_negative='+negatives.length+' explicit_positive='+positives.length+' MODEL_ONLY');
