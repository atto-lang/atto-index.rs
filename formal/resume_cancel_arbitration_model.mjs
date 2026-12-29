// Host-only bounded arbitration model: a single suspended frame, two contenders.
// Read and compare/exchange are separate actions; the winning claimant owns cleanup.
// This models sequentially consistent CAS, not a scheduler or weak-memory implementation.
function checkModel(){
 const actions=["read:R","read:C","cas:R","cas:C","drop:R","drop:C","finish:R","finish:C"];
 const initial={phase:"suspended",snap:[null,null],won:[false,false],debt:2,retired:0};
 const key=s=>JSON.stringify(s), idx=k=>k==="R"?0:1;
 function step(s,a,mut=""){
  const [op,k]=a.split(":"),i=idx(k),t={...s,snap:[...s.snap],won:[...s.won]};
  if(op==="read"){
   if(s.snap[i]!==null||s.won[i])return null;
   t.snap[i]=s.phase;
  }else if(op==="cas"){
   if(s.snap[i]===null||s.won[i])return null;
   const success=s.snap[i]==="suspended"&&(s.phase==="suspended"||mut==="stale-cas");
   t.snap[i]=null;if(success){t.phase=k;t.won[i]=true;}
  }else if(op==="drop"){
   if((s.phase!==k&&mut!=="loser-drop")||!s.debt)return null;
   t.debt--;t.retired++;
  }else if(op==="finish"){
   if(s.phase!==k||(s.debt&&mut!=="early-finish"))return null;
   t.phase="done";
  }else throw Error("unknown op");
  return t;
 }
 // Independent relational oracle constructs admissible successors from phase.
 function oracle(s){
  const out=new Map();
  for(const [i,k] of ["R","C"].entries()){
   if(!s.won[i]&&s.snap[i]===null){const snap=s.snap.slice();snap[i]=s.phase;out.set("read:"+k,{...s,snap});}
   if(!s.won[i]&&s.snap[i]!==null){
    const snap=s.snap.slice();snap[i]=null;
    if(s.phase==="suspended"&&s.snap[i]==="suspended"){
     const won=s.won.slice();won[i]=true;out.set("cas:"+k,{...s,snap,won,phase:k});
    }else out.set("cas:"+k,{...s,snap});
   }
  }
  if(s.phase==="R"||s.phase==="C"){
   if(s.debt>0)out.set("drop:"+s.phase,{...s,debt:s.debt-1,retired:s.retired+1});
   else out.set("finish:"+s.phase,{...s,phase:"done"});
  }
  return out;
 }
 const mutants=["stale-cas","loser-drop","early-finish"], witnesses={};
 const states=new Map([[key(initial),initial]]),queue=[initial];let transitions=0,accepted=0,terminal=0,completion=0;
 for(let j=0;j<queue.length;j++){
  const s=queue[j],n=s.won.filter(Boolean).length;
  if(n>1||s.retired+s.debt!==2||s.debt<0||s.retired<0)throw Error("exclusive winner or conservation");
  if(s.phase==="suspended"&&(n||s.retired))throw Error("premature cleanup");
  if((s.phase==="R"||s.phase==="C")&&(n!==1||!s.won[idx(s.phase)]))throw Error("wrong claimant");
  if(s.phase==="done"){terminal++;if(n!==1||s.debt!==0||s.retired!==2)throw Error("terminal obligation");}
  if(s.phase==="R"||s.phase==="C"){
   let z=s;const k=s.phase;
   while(z.debt)z=step(z,"drop:"+k);
   z=step(z,"finish:"+k);if(z?.phase!=="done")throw Error("cleanup witness");completion++;
  }
  const expected=oracle(s);
  for(const a of actions){
   transitions++;const t=step(s,a),e=expected.get(a)??null;
   if(key(t)!==key(e))throw Error("oracle mismatch "+a);
   if(t){accepted++;const id=key(t);if(!states.has(id)){states.set(id,t);queue.push(t);}}
   for(const m of mutants)if(!witnesses[m]&&key(step(s,a,m))!==key(e))witnesses[m]={state:s,action:a};
  }
 }
 if(Object.keys(witnesses).length!==mutants.length||!terminal||!completion)throw Error("incomplete coverage");
 return {states:states.size,transitions,accepted,terminal,completion,mutations:Object.keys(witnesses).sort()};
}
console.log(JSON.stringify(checkModel()));
