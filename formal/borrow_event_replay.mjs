// Independent diagnostic replay of the existing Rust borrow-event export.
// No independent typed-IR census, implicit destruction or native lowering proof.
export function replayBorrowReceipt(record, expected, limit=20000) {
 const fail=m=>{throw Error(m)}, need=(p,m)=>{if(!p)fail(m)};
 const integer=n=>Number.isSafeInteger(n)&&n>=0&&n<=0xffffffff;
 const positive=n=>integer(n)&&n>0;
 const keys=(o,w)=>{need(o&&typeof o==="object"&&!Array.isArray(o),"object");need(Object.keys(o).length===w.length&&w.every(k=>Object.hasOwn(o,k)),"fields");};
 const hex=(s,n)=>typeof s==="string"&&s.length===n&&/^[0-9a-f]+$/.test(s);
 need(Number.isInteger(limit)&&limit>=1&&limit<=20000,"state limit");
 need(expected&&hex(expected.compilerGitSha,40)&&hex(expected.sourceSha256,64)&&typeof expected.case==="string"&&typeof expected.function==="string","expected identity");
 need(record?.schema==="atto-borrow-backend-report-v1"&&record.backend==="rs"&&record.compilerGitSha===expected.compilerGitSha&&record.case===expected.case&&record.function===expected.function,"report identity");
 if(!record.mir)return {verdict:"inconclusive",reason:"graph_unavailable"};
 const g=record.mir;
 keys(g,["version","producer","entry","expectedInstructionIds","blocks"]);
 need(g.version==="atto-borrow-mir-v1"&&g.entry===0,"graph version/entry");
 keys(g.producer,["compilerGitSha","sourceSha256","sourceUnitId","functionId"]);
 need(g.producer.compilerGitSha===expected.compilerGitSha&&g.producer.sourceSha256===expected.sourceSha256&&g.producer.sourceUnitId===1&&positive(g.producer.functionId),"graph identity");
 need(Array.isArray(g.blocks)&&g.blocks.length>=1&&g.blocks.length<=1024,"blocks");
 const blockMap=new Map(),census=[],supported=new Set(["Init","Read","Borrow","WriteThrough","EndBorrow","Move","Drop","Return"]);
 let unsupported=false;
 for(const b of g.blocks){
  keys(b,["id","instructions","successors"]);need(integer(b.id)&&!blockMap.has(b.id),"block identity");
  need(Array.isArray(b.instructions)&&b.instructions.length<=1024&&Array.isArray(b.successors)&&b.successors.length<=2&&b.successors.every(integer)&&new Set(b.successors).size===b.successors.length,"block shape");
  blockMap.set(b.id,b);
  for(const [i,ins] of b.instructions.entries()){
   keys(ins,["instructionId","sourceNodeId","effect","op"]);
   need(positive(ins.instructionId)&&Number.isSafeInteger(ins.sourceNodeId)&&ins.sourceNodeId>0&&ins.op&&typeof ins.op.op==="string","instruction identity");
   need(ins.effect===(ins.op.op==="Return"?"Control":"Ownership"),"effect");
   census.push(ins.instructionId);need(census.length<=16384,"instruction budget");
   const o=ins.op,k=o.op;
   if(!supported.has(k)){unsupported=true;continue;}
   if(k==="Init"){keys(o,["op","owner","copy","send"]);need(positive(o.owner)&&typeof o.copy==="boolean"&&o.send===false,"init");}
   if(k==="Read"||k==="Drop"){keys(o,["op","owner"]);need(positive(o.owner),"owner");}
   if(k==="Borrow"){keys(o,["op","owner","loan","kind"]);need(positive(o.owner)&&positive(o.loan)&&["Shared","Mutable"].includes(o.kind),"loan");}
   if(k==="WriteThrough"){keys(o,["op","owner","loan"]);need(positive(o.owner)&&positive(o.loan),"write");}
   if(k==="EndBorrow"){keys(o,["op","loan"]);need(positive(o.loan),"loan");}
   if(k==="Move"){keys(o,["op","from","into"]);need(positive(o.from)&&positive(o.into),"move");}
   if(k==="Return"){keys(o,["op"]);need(i===b.instructions.length-1&&b.successors.length===0,"return terminator");}
  }
  if(!b.successors.length)need(b.instructions.at(-1)?.op.op==="Return","missing return");
 }
 need(blockMap.has(0)&&Array.isArray(g.expectedInstructionIds)&&g.expectedInstructionIds.length===census.length&&census.every((id,i)=>id===i+1&&g.expectedInstructionIds[i]===id),"self-reported census mismatch");
 for(const b of g.blocks)need(b.successors.every(x=>blockMap.has(x)),"dangling edge");
 const reachable=new Set(),work=[0];for(let i=0;i<work.length;i++){const b=work[i];if(reachable.has(b))continue;reachable.add(b);for(const x of blockMap.get(b).successors)work.push(x);}
 need(reachable.size===blockMap.size,"unreachable block");
 if(unsupported)return {verdict:"inconclusive",reason:"unsupported_operation"};
 const initial={owners:new Map(),loans:new Map()};
 const seen=new Set(),queue=[{id:0,state:initial}];let visits=0,steps=0,returns=0;
 const sorted=m=>[...m].sort(([a],[b])=>a-b);
 for(let i=0;i<queue.length;i++){
  const {id,state}=queue[i],key=JSON.stringify([id,sorted(state.owners),sorted(state.loans)]);
  if(seen.has(key))continue;if(seen.size===limit)return {verdict:"inconclusive",reason:"state_budget",states:seen.size};
  seen.add(key);visits++;
  const owners=new Map(state.owners),loans=new Map(state.loans),b=blockMap.get(id);
  const active=owner=>[...loans.values()].filter(l=>l.owner===owner),exclusive=owner=>active(owner).some(l=>l.kind==="Mutable");
  for(const ins of b.instructions){
   steps++;const o=ins.op,k=o.op;let reason=null;
   if(k==="Init"){if(owners.has(o.owner))reason="owner_already_live";else owners.set(o.owner,o.copy);}
   if(k==="Read"){if(!owners.has(o.owner))reason="owner_not_live";else if(exclusive(o.owner))reason="exclusive_loan";}
   if(k==="Borrow"){
    if(!owners.has(o.owner))reason="owner_not_live";
    else if(loans.has(o.loan)||exclusive(o.owner)||(o.kind==="Mutable"&&active(o.owner).length))reason="loan_conflict";
    else loans.set(o.loan,{owner:o.owner,kind:o.kind});
   }
   if(k==="WriteThrough"){const l=loans.get(o.loan);if(!owners.has(o.owner)||!l||l.owner!==o.owner||l.kind!=="Mutable")reason="invalid_write_through";}
   if(k==="EndBorrow"){if(!loans.delete(o.loan))reason="loan_not_live";}
   if(k==="Move"){
    if(!owners.has(o.from))reason="owner_not_live";
    else if(owners.has(o.into)||active(o.from).length)reason="invalid_move";
    else {owners.set(o.into,owners.get(o.from));owners.delete(o.from);}
   }
   if(k==="Drop"){
    if(!owners.has(o.owner))reason="owner_not_live";
    else if(active(o.owner).length)reason="live_loan_at_drop";
    else owners.delete(o.owner);
   }
   if(k==="Return"){if(loans.size)reason="live_loan_at_return";else returns++;}
   if(reason)return {verdict:"reject",reason,block:id,instruction:ins.instructionId,states:visits,steps};
  }
  for(const target of b.successors)queue.push({id:target,state:{owners,loans}});
 }
 if(!returns)return {verdict:"inconclusive",reason:"no_reached_return",states:visits,steps};
 return {verdict:"accept",states:visits,steps,returns,scope:"recorded_events_only"};
}
