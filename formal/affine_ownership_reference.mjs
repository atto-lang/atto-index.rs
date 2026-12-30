// Finite single-resource ownership reference. Not a production borrow checker.
// Two owner slots and two distinct loan slots. No allocation/reuse or reborrow.
const slots=['A','B'];
const requireState=(ok,m)=>{if(!ok)throw Error('ownership reference: '+m)};
export function validOwnership(s){
 return !!s&&typeof s==='object'&&!Array.isArray(s)&&Object.keys(s).length===4&&
  (s.owner===null||slots.includes(s.owner))&&typeof s.destroyed==='boolean'&&
  Array.isArray(s.loans)&&s.loans.length===2&&s.loans.every(x=>['none','shared','mutable'].includes(x))&&
  typeof s.suspended==='boolean'&&
  ((s.owner===null)===s.destroyed)&&
  (!s.destroyed||s.loans.every(x=>x==='none'))&&
  (s.loans.filter(x=>x==='mutable').length===0||s.loans.filter(x=>x!=='none').length===1)&&
  (!s.suspended||s.loans.every(x=>x==='none'));
}
export function ownershipStep(s,event){
 requireState(validOwnership(s),'invalid state');
 requireState(event&&typeof event==='object'&&!Array.isArray(event),'invalid event');
 const out={owner:s.owner,destroyed:s.destroyed,loans:[...s.loans],suspended:s.suspended};
 const free=s.loans.every(x=>x==='none'),owned=slots.includes(event.owner)&&event.owner===s.owner&&!s.destroyed;
 const token=event.token===0||event.token===1;
 let allowed=false;
 switch(event.op){
  case 'move':
   allowed=!s.suspended&&owned&&free&&slots.includes(event.to)&&event.to!==event.owner;
   if(allowed)out.owner=event.to;break;
  case 'drop':
   allowed=!s.suspended&&owned&&free;
   if(allowed){out.owner=null;out.destroyed=true;}break;
  case 'read':
   allowed=!s.suspended&&owned&&!s.loans.includes('mutable');break;
  case 'write':
   allowed=!s.suspended&&owned&&free;break;
  case 'borrow_shared':
   allowed=!s.suspended&&owned&&token&&s.loans[event.token]==='none'&&!s.loans.includes('mutable');
   if(allowed)out.loans[event.token]='shared';break;
  case 'borrow_mutable':
   allowed=!s.suspended&&owned&&token&&free;
   if(allowed)out.loans[event.token]='mutable';break;
  case 'loan_read':
   allowed=!s.suspended&&token&&s.loans[event.token]!=='none';break;
  case 'loan_write':
   allowed=!s.suspended&&token&&s.loans[event.token]==='mutable';break;
  case 'release':
   allowed=!s.suspended&&token&&s.loans[event.token]!=='none';
   if(allowed)out.loans[event.token]='none';break;
  case 'suspend':
   allowed=!s.suspended&&free;
   if(allowed)out.suspended=true;break;
  case 'resume':
   allowed=s.suspended;
   if(allowed)out.suspended=false;break;
 }
 requireState(validOwnership(out),'transition violated invariant');
 return {allowed,state:out,evidence:'model_only',check_elision:false};
}
