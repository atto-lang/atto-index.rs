// Host-only reference model for two owner slots, two loan slots, and a bounded
// three-allocation history. Distinct allocation identities survive owner moves.
// Cleanup is an atomic abstraction of a nonthrowing destructor sequence.
function verify(){
 const max=3,initial={owners:[-1,-1],loans:[-1,-1],next:0,retired:0};
 const operations=["new:0","new:1","move:0:1","move:1:0","borrow:0:0","borrow:0:1","borrow:1:0","borrow:1:1","end:0","end:1","drop:0","drop:1","cleanup"];
 const key=s=>JSON.stringify(s);
 function step(s,op,mut=""){
  const [kind,a,b]=op.split(":"),i=Number(a),j=Number(b),id=s.owners[i];
  const t={owners:s.owners.slice(),loans:s.loans.slice(),next:s.next,retired:s.retired};
  switch(kind){
   case "new":
    if(id!==-1||s.next===max)return null;
    t.owners[i]=s.next;t.next++;break;
   case "move":
    if(id===-1||s.owners[j]!==-1||(s.loans.includes(id)&&mut!=="move_borrowed"))return null;
    t.owners[j]=id;t.owners[i]=-1;break;
   case "borrow":
    if(id===-1||s.loans[j]!==-1)return null;t.loans[j]=id;break;
   case "end":
    if(s.loans[i]===-1)return null;t.loans[i]=-1;break;
   case "drop":
    if(id===-1||s.loans.includes(id))return null;t.owners[i]=-1;
    if(mut!=="forget_retire")t.retired|=1<<id;break;
   case "cleanup":
    if(s.owners.every(x=>x===-1))return null;
    if(mut!=="leave_loan")t.loans.fill(-1);
    for(let k=1;k>=0;k--)if(t.owners[k]!==-1){t.retired|=1<<t.owners[k];t.owners[k]=-1;}
    break;
   default:throw Error("operation");
  }
  return t;
 }
 // Separate ledger indexed by allocation identity, not by slot. An allocation
 // is either owned by exactly one slot or retired. Loans are capabilities.
 function ledger(s){
  return Array.from({length:s.next},(_,id)=>({id,slot:s.owners.indexOf(id),dead:!!(s.retired&(1<<id)),caps:s.loans.flatMap((x,j)=>x===id?[j]:[])}));
 }
 function oracle(s,op){
  const records=ledger(s),[kind,a,b]=op.split(":"),i=Number(a),j=Number(b);
  const r=records.find(x=>!x.dead&&x.slot===i),dest=records.some(x=>!x.dead&&x.slot===j);
  const cap=k=>records.find(x=>x.caps.includes(k));
  if(kind==="new"){if(r||records.length===max)return null;records.push({id:records.length,slot:i,dead:false,caps:[]});}
  else if(kind==="move"){if(!r||dest||r.caps.length)return null;r.slot=j;}
  else if(kind==="borrow"){if(!r||cap(j))return null;r.caps.push(j);}
  else if(kind==="end"){const q=cap(i);if(!q)return null;q.caps=q.caps.filter(k=>k!==i);}
  else if(kind==="drop"){if(!r||r.caps.length)return null;r.dead=true;r.slot=-1;}
  else if(kind==="cleanup"){if(records.every(q=>q.dead))return null;for(const q of records){q.dead=true;q.slot=-1;q.caps=[];}}
  const t={owners:[-1,-1],loans:[-1,-1],next:records.length,retired:0};
  for(const q of records){if(q.dead)t.retired|=1<<q.id;else t.owners[q.slot]=q.id;for(const k of q.caps)t.loans[k]=q.id;}
  return t;
 }
 const queue=[{s:initial,path:[]}],seen=new Set([key(initial)]),mutants=["move_borrowed","forget_retire","leave_loan"],witnesses={};
 let transitions=0,admitted=0,cleanup=0,reused=0,twoLive=0;
 for(let q=0;q<queue.length;q++){
  const {s,path}=queue[q];const active=s.owners.filter(x=>x!==-1);
  if(new Set(active).size!==active.length||s.next>max)throw Error("owner uniqueness");
  for(let id=0;id<s.next;id++)if(Number(active.includes(id))+Number(!!(s.retired&(1<<id)))!==1)throw Error("conservation");
  if(s.loans.some(id=>id!==-1&&!active.includes(id)))throw Error("dangling loan");
  if(active.length===2)twoLive++;
  if(s.next===max&&active.length)reused++;
  const c=step(s,"cleanup");
  if(c){cleanup++;if(c.owners.some(x=>x!==-1)||c.loans.some(x=>x!==-1)||c.retired!==(1<<s.next)-1)throw Error("cleanup debt");}
  for(const op of operations){
   transitions++;const t=step(s,op),r=oracle(s,op);
   if(key(t)!==key(r))throw Error("ledger mismatch");
   if(t){admitted++;if(!seen.has(key(t))){seen.add(key(t));queue.push({s:t,path:[...path,op]});}}
   for(const m of mutants)if(!witnesses[m]&&key(step(s,op,m))!==key(r))witnesses[m]=[...path,op];
  }
 }
 if(!twoLive||!reused||!cleanup||Object.keys(witnesses).length!==mutants.length)throw Error("coverage");
 return {states:seen.size,transitions,admitted,cleanup_witnesses:cleanup,two_live_states:twoLive,reused_slot_history_states:reused,mutations:witnesses};
}
console.log(JSON.stringify(verify()));
