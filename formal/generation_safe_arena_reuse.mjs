// Bounded, sequential two-slot arena reference refinement. No runtime proof.
const N=2,G=2,L=2,owners=["a","b"];
const initial=()=>Array.from({length:N},()=>({gen:0,owner:null,epoch:0,loan:null}));
const copy=x=>JSON.parse(JSON.stringify(x)),key=x=>JSON.stringify(x);
const actions=[];
for(const owner of owners)actions.push({op:"alloc",owner});
for(let slot=0;slot<N;slot++)for(let gen=1;gen<=G;gen++){
 for(const owner of owners){
  for(const op of ["read","drop","move","borrow_shared","borrow_mut"])actions.push({op,slot,gen,owner});
 }
 for(let epoch=1;epoch<=L;epoch++)for(const op of ["end","loan_read","loan_write"])actions.push({op,slot,gen,epoch});
}
function physical(s,a,mutant=""){
 const t=copy(s);
 if(a.op==="alloc"){
  if(t.some(x=>x.owner===a.owner))return null;
  const reusable=x=>x.owner===null&&(x.gen<G||mutant==="wrap");
  const i=mutant==="last_free"?t.findLastIndex(reusable):t.findIndex(reusable);
  if(i<0)return null;
  const gen=t[i].gen===G?1:t[i].gen+1;
  t[i]={gen,owner:a.owner,epoch:0,loan:null};return t;
 }
 const x=t[a.slot];if(!x.owner||(mutant!=="ignore_generation"&&x.gen!==a.gen))return null;
 if(a.op==="end"||a.op==="loan_read"||a.op==="loan_write"){
  if(!x.loan||(mutant!=="ignore_loan_epoch"&&x.epoch!==a.epoch))return null;
  if(a.op==="loan_write"&&x.loan!=="mutable")return null;
  if(a.op==="end")x.loan=null;
  return t;
 }
 if(x.owner!==a.owner)return null;
 if(a.op==="read")return x.loan==="mutable"?null:t;
 if(a.op==="drop"||a.op==="move"){
  if(x.loan&&mutant!=="ignore_loan")return null;
  if(a.op==="drop"){x.owner=null;x.loan=null;return t;}
  const other=a.owner==="a"?"b":"a";
  if(t.some(y=>y.owner===other))return null;x.owner=other;return t;
 }
 if(x.loan||x.epoch===L)return null;
 x.epoch++;x.loan=a.op==="borrow_shared"?"shared":"mutable";return t;
}
// Independent abstract history: each successful allocation adds a resource
// identity permanently; release retires that identity, never edits history
// into a different generation. Borrow epochs are likewise append-only.
function abstract(history,a){
 const h=copy(history);
 const live=h.filter(r=>r.owner!==null);
 if(a.op==="alloc"){
  if(live.some(r=>r.owner===a.owner))return null;
  for(let s=0;s<N;s++){
   const used=h.filter(r=>r.slot===s);
   if(used.length<G&&!used.some(r=>r.owner!==null)){
    h.push({slot:s,gen:used.length+1,owner:a.owner,loans:[]});return h;
   }
  }return null;
 }
 const r=live.find(r=>r.slot===a.slot&&r.gen===a.gen);
 if(!r)return null;
 const active=r.loans.find(l=>l.active);
 if(["end","loan_read","loan_write"].includes(a.op)){
  const loan=r.loans[a.epoch-1];
  if(!loan?.active)return null;
  if(a.op==="loan_write"&&loan.kind!=="mutable")return null;
  if(a.op==="end")loan.active=false;
  return h;
 }
 if(r.owner!==a.owner)return null;
 switch(a.op){
  case "read":return active?.kind==="mutable"?null:h;
  case "drop":if(active)return null;r.owner=null;return h;
  case "move":{
   const destination=owners.find(o=>o!==a.owner);
   if(active||live.some(q=>q.owner===destination))return null;
   r.owner=destination;return h;
  }
  case "borrow_shared":case "borrow_mut":
   if(active||r.loans.length>=L)return null;
   r.loans.push({active:true,kind:a.op==="borrow_shared"?"shared":"mutable"});return h;
  default:throw Error("unmodelled action");
 }
}
function project(h){
 return initial().map((empty,s)=>{
  const r=h.filter(r=>r.slot===s).at(-1);
  if(!r)return empty;
  return {gen:r.gen,owner:r.owner,epoch:r.loans.length,loan:r.loans.find(l=>l.active)?.kind??null};
 });
}
function invariants(s,h){
 if(key(s)!==key(project(h)))throw Error("history projection mismatch");
 const live=s.filter(x=>x.owner!==null);
 if(new Set(live.map(x=>x.owner)).size!==live.length)throw Error("duplicated owner");
 if(s.some(x=>x.loan!==null&&x.owner===null))throw Error("orphan loan");
 if(h.length!==s.reduce((a,x)=>a+x.gen,0))throw Error("allocation conservation");
 const destroyed=h.filter(r=>r.owner===null).length;
 if(h.length!==destroyed+live.length)throw Error("destruction conservation");
 if(h.some(r=>r.owner===null&&r.loans.some(l=>l.active)))throw Error("destroyed live loan");
}
const mutants=["ignore_generation","ignore_loan","wrap","last_free","ignore_loan_epoch"];
const witnesses={};
let transitions=0,accepted=0,rejected=0,terminal=0,reuse=0,stale=0,borrowStale=0;
const queue=[{s:initial(),h:[]}],seen=new Set([key(initial())]);
for(let i=0;i<queue.length;i++){
 const {s,h}=queue[i];invariants(s,h);
 if(s.every(x=>x.owner===null&&x.gen===G))terminal++;
 for(const a of actions){
  transitions++;
  const before=key(s),history=key(h),p=physical(s,a),q=abstract(h,a);
  if(key(s)!==before||key(h)!==history)throw Error("input mutated");
  if((p===null)!==(q===null))throw Error("admission mismatch");
  if(p!==null){
   accepted++;invariants(p,q);
   if(a.op==="alloc"&&p.some((x,i)=>x.gen>s[i].gen&&s[i].gen>0))reuse++;
   const k=key(p);if(!seen.has(k)){seen.add(k);queue.push({s:p,h:q});}
  }else{
   rejected++;
   if(a.slot!==undefined&&s[a.slot].owner!==null&&s[a.slot].gen!==a.gen)stale++;
   if(a.epoch!==undefined&&s[a.slot].gen===a.gen&&s[a.slot].loan&&s[a.slot].epoch!==a.epoch)borrowStale++;
  }
  for(const mutant of mutants)if(!witnesses[mutant]){
   const r=physical(s,a,mutant);
   if(key(r)!==key(p))witnesses[mutant]={state:s,action:a};
  }
 }
}
if(Object.keys(witnesses).length!==mutants.length||!terminal||!reuse||!stale||!borrowStale)throw Error("incomplete model");
console.log(JSON.stringify({states:seen.size,transitions,accepted,rejected,terminal_states:terminal,reuse_edges:reuse,stale_generation_rejections:stale,stale_loan_rejections:borrowStale,detected_mutations:Object.keys(witnesses)}));
