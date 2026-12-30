// Reference checker for explicit resource operations. Not a compiler certificate
// authenticator: the caller must eventually bind an independently complete IR census.
export function checkResourceCfg(g) { return checkResourceCfgInner(g,false); }
export function checkResourceCfgWithSuspension(g) { return checkResourceCfgInner(g,true); }
function checkResourceCfgInner(g,collect) {
 const suspensions=[];
 const need=(x,m)=>{if(!x)throw Error(m)};
 const keys=(x,ks)=>{need(x&&typeof x==="object"&&!Array.isArray(x)&&Object.keys(x).length===ks.length&&ks.every(k=>Object.hasOwn(x,k)),"shape")};
 const names=(v,max)=>Array.isArray(v)&&v.length<=max&&new Set(v).size===v.length&&v.every(x=>typeof x==="string"&&/^[A-Za-z_][A-Za-z0-9_]{0,63}$/.test(x));
 keys(g,["schema","resources","owners","loans","entry","blocks"]);
 need(g.schema==="atto-resource-cfg-reference-v1"&&names(g.resources,16)&&names(g.owners,16)&&names(g.loans,16),"schema/identity");
 need(Array.isArray(g.blocks)&&g.blocks.length>0&&g.blocks.length<=128,"block budget");
 const map=new Map(),edges=new Map();let count=0;
 const ix=(kind,x)=>{const i=g[kind].indexOf(x);need(i>=0,"unknown "+kind);return i};
 for(const b of g.blocks){
  keys(b,["id","ops","term"]);need(names([b.id],1)&&!map.has(b.id)&&Array.isArray(b.ops),"block");
  map.set(b.id,b);
  for(const o of b.ops){
   need(++count<=4096&&o&&typeof o.op==="string","operation budget");
   switch(o.op){
    case "alloc":keys(o,["op","resource","owner"]);ix("resources",o.resource);ix("owners",o.owner);break;
    case "move":keys(o,["op","from","to"]);ix("owners",o.from);ix("owners",o.to);break;
    case "borrow":keys(o,["op","owner","loan","kind"]);ix("owners",o.owner);ix("loans",o.loan);need(["shared","mutable"].includes(o.kind),"loan kind");break;
    case "end":case "write":keys(o,["op","loan"]);ix("loans",o.loan);break;
    case "read":case "drop":keys(o,["op","owner"]);ix("owners",o.owner);break;
    case "suspend":keys(o,["op"]);break;
    default:throw Error("unsupported resource operation");
   }
  }
  const t=b.term;need(t&&typeof t.op==="string","terminator");
  switch(t.op){
   case "return":case "throw":keys(t,["op"]);edges.set(b.id,[]);break;
   case "goto":keys(t,["op","target"]);edges.set(b.id,[t.target]);break;
   case "branch":keys(t,["op","yes","no"]);edges.set(b.id,[t.yes,t.no]);break;
   case "may_fail":keys(t,["op","normal","exceptional"]);edges.set(b.id,[t.normal,t.exceptional]);break;
   default:throw Error("unsupported terminator");
  }
 }
 need(map.has(g.entry),"entry");
 for(const es of edges.values())need(es.every(x=>map.has(x)),"dangling edge");
 // Each abstract allocation identity is single-use. Loops may carry live
 // resources, but repeated allocation of a retired identity is refused.
 const initial={resources:g.resources.map(()=>0),owners:g.owners.map(()=>-1),loans:g.loans.map(()=>null)};
 const entries=new Map([[g.entry,JSON.stringify(initial)]]),queue=[g.entry];let transfers=0,normal=0,exceptional=0;
 const reject=(reason,block,operation)=>({verdict:"reject",reason,block,operation});
 for(let at=0;at<queue.length;at++){
  const id=queue[at],b=map.get(id),s=JSON.parse(entries.get(id));
  const active=r=>s.loans.filter(l=>l?.resource===r);
  for(let i=0;i<b.ops.length;i++){
   const o=b.ops[i],k=o.op;let err=null;transfers++;
   if(k==="alloc"){
    const r=ix("resources",o.resource),a=ix("owners",o.owner);
    if(s.resources[r]!==0||s.owners[a]!==-1)err="allocation_identity_reuse";
    else{s.resources[r]=1;s.owners[a]=r}
   }else if(k==="move"){
    const a=ix("owners",o.from),z=ix("owners",o.to),r=s.owners[a];
    if(r<0||s.owners[z]!==-1||active(r).length)err="invalid_move";
    else{s.owners[a]=-1;s.owners[z]=r}
   }else if(k==="borrow"){
    const r=s.owners[ix("owners",o.owner)],l=ix("loans",o.loan),a=active(r);
    if(r<0||s.loans[l]||a.some(x=>x.kind==="mutable")||(o.kind==="mutable"&&a.length))err="loan_conflict";
    else s.loans[l]={resource:r,kind:o.kind}
   }else if(k==="end"){
    const l=ix("loans",o.loan);if(!s.loans[l])err="dead_loan";else s.loans[l]=null
   }else if(k==="read"){
    const r=s.owners[ix("owners",o.owner)];if(r<0||active(r).some(l=>l.kind==="mutable"))err="invalid_owner_read"
   }else if(k==="write"){
    if(s.loans[ix("loans",o.loan)]?.kind!=="mutable")err="invalid_loan_write"
   }else if(k==="drop"){
    const a=ix("owners",o.owner),r=s.owners[a];
    if(r<0||active(r).length)err="invalid_drop";else{s.owners[a]=-1;s.resources[r]=2}
   }else if(k==="suspend"){
    if(s.loans.some(Boolean))err="unqualified_loan_across_suspend";
    else if(collect)suspensions.push({block:id,operation:i,retained:s.owners.flatMap((r,a)=>r<0?[]:[{resource:g.resources[r],owner:g.owners[a]}])});
   }
   if(err)return reject(err,id,i);
   // Independent resource conservation at every admitted instruction.
   for(let r=0;r<s.resources.length;r++){
    const live=s.owners.filter(x=>x===r).length;
    need(live===(s.resources[r]===1?1:0),"resource conservation");
    need(s.resources[r]===1||active(r).length===0,"loan without live resource");
   }
  }
  const targets=edges.get(id);
  if(!targets.length){
   if(s.owners.some(x=>x!==-1)||s.loans.some(Boolean)||s.resources.includes(1))return reject("outstanding_exit_debt",id,b.ops.length);
   if(b.term.op==="return")normal++;else exceptional++;
  }
  const out=JSON.stringify(s);
  for(const target of targets){
   if(entries.has(target)){if(entries.get(target)!==out)return reject("incompatible_join",target,0);}
   else {entries.set(target,out);queue.push(target)}
  }
 }
 if(entries.size!==map.size)return {verdict:"reject",reason:"unreachable_block"};
 if(normal+exceptional===0)return {verdict:"inconclusive",reason:"no_exit"};
 return {verdict:"accept",scope:"explicit_single_generation_resource_events",blocks:entries.size,transfers,normal_exits:normal,exceptional_exits:exceptional,...(collect?{suspensions}:{})};
}
