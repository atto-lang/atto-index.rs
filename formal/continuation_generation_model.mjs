// Host-only bounded state model: repeated suspension with generation-tagged claims.
// Atomic operations are sequentially consistent; no scheduler fairness claim.
function verify(){
 const MAX=2, initial={gen:0,phase:"S",tickets:[-1,-1],claims:[0,0,0],debt:2,retired:0};
 const actions=["readR","readC","claimR","claimC","resuspend","dropR","dropC","finishR","finishC"];
 const key=s=>JSON.stringify(s);
 function step(s,a,mut=""){
  const t={...s,tickets:s.tickets.slice(),claims:s.claims.slice()};
  const i=a.endsWith("R")?0:1,k=i===0?"R":"C";
  if(a.startsWith("read")){
   if(s.phase!=="S"||s.tickets[i]!==-1)return null;
   t.tickets[i]=s.gen;
  }else if(a.startsWith("claim")){
   if(s.tickets[i]===-1)return null;
   t.tickets[i]=-1;
   if(s.phase==="S"&&(s.tickets[i]===s.gen||mut==="ignore_generation")){
    t.phase=k;t.claims[s.gen]++;
   }
  }else if(a==="resuspend"){
   if(s.phase!=="R"||s.debt!==2||s.gen===MAX)return null;
   t.gen=mut==="reuse_generation"?s.gen:s.gen+1;t.phase="S";
  }else if(a.startsWith("drop")){
   if(!s.debt||(s.phase!==k&&mut!=="loser_cleanup"))return null;
   t.debt--;t.retired++;
  }else if(a.startsWith("finish")){
   if(s.phase!==k||(s.debt&&mut!=="early_finish"))return null;
   t.phase="D";
  }else throw Error("bad operation");
  return t;
 }
 // Independent relation by phase, not by operation dispatcher.
 function oracle(s){
  const m=new Map(),record=(a,changes)=>m.set(a,{...s,...changes});
  for(let i=0;i<2;i++){
   const k=i===0?"R":"C";
   if(s.phase==="S"&&s.tickets[i]===-1){const tickets=s.tickets.slice();tickets[i]=s.gen;record("read"+k,{tickets});}
   if(s.tickets[i]!==-1){
    const tickets=s.tickets.slice();tickets[i]=-1;
    if(s.phase==="S"&&s.tickets[i]===s.gen){
     const claims=s.claims.slice();claims[s.gen]++;
     record("claim"+k,{tickets,claims,phase:k});
    }else record("claim"+k,{tickets});
   }
  }
  if(s.phase==="R"&&s.gen<MAX&&s.retired===0)record("resuspend",{gen:s.gen+1,phase:"S"});
  if(s.phase==="R"||s.phase==="C"){
   if(s.debt)record("drop"+s.phase,{debt:s.debt-1,retired:s.retired+1});
   else record("finish"+s.phase,{phase:"D"});
  }
  return m;
 }
 const mutants=["ignore_generation","reuse_generation","loser_cleanup","early_finish"],witnesses={};
 const seen=new Set([key(initial)]),queue=[{s:initial,path:[]}];let transitions=0,accepted=0,stale=0,terminal=0,repeated=0,completion=0;
 for(let j=0;j<queue.length;j++){
  const {s,path}=queue[j];
  if(s.gen<0||s.gen>MAX||s.debt+s.retired!==2||s.debt<0||s.retired<0)throw Error("resource conservation");
  if(s.claims.some((n,i)=>n!==((i<s.gen||i===s.gen&&s.phase!=="S")?1:0)))throw Error("exclusive epoch claim");
  if(s.phase==="S"&&s.retired)throw Error("suspended partial cleanup");
  if(s.phase==="D"){terminal++;if(s.debt!==0||s.retired!==2)throw Error("terminal debt");}
  if(s.gen===MAX)repeated++;
  if(s.phase==="R"||s.phase==="C"){
   let z=s;while(z.debt)z=step(z,"drop"+s.phase);
   z=step(z,"finish"+s.phase);if(z?.phase!=="D")throw Error("cleanup completion witness");completion++;
  }
  const ref=oracle(s);
  for(const a of actions){
   transitions++;const t=step(s,a),e=ref.get(a)??null;
   if(key(t)!==key(e))throw Error("reference mismatch "+a);
   if(t){
    accepted++;
    if(a.startsWith("claim")&&s.phase==="S"){
     const i=a.endsWith("R")?0:1;
     if(s.tickets[i]>=0&&s.tickets[i]!==s.gen){stale++;if(t.phase!=="S")throw Error("stale claim");}
    }
    if(!seen.has(key(t))){seen.add(key(t));queue.push({s:t,path:[...path,a]});}
   }
   for(const m of mutants)if(!witnesses[m]&&key(step(s,a,m))!==key(e))witnesses[m]=[...path,a];
  }
 }
 if(!stale||!terminal||!repeated||!completion||Object.keys(witnesses).length!==mutants.length)throw Error("incomplete coverage");
 return {states:seen.size,transitions,accepted,stale_claim_rejections:stale,terminal,repeated_generation_states:repeated,completion_witnesses:completion,mutations:witnesses};
}
console.log(JSON.stringify(verify()));
