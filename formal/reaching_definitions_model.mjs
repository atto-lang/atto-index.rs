// Host-only bounded reference for MAY reaching definitions, not the native
// SSA verifier or a proof of path feasibility. Each block has read-before
// and read-after observation points, and zero, one, or two scalar writes.
const N=3, vars=['x','y'];
const possibleEdges=[[0,1],[0,2],[1,1],[1,2],[2,1],[2,2]];
const writes=[[],['x'],['y'],['x','y']];
const init=['param:x','param:y'];
const require=(b,m)=>{if(!b)throw Error(m)};
const key=(b,v)=>'b'+b+':'+v;
const canonical=sets=>sets.map(row=>row.map(s=>[...s].sort()));
function graph(mask){return Array.from({length:N},(_,i)=>possibleEdges.filter(([a,b],j)=>a===i&&(mask&(1<<j))).map(e=>e[1]));}
// Independent path-state enumeration. A state records the last actual write
// to each variable. Repeated (block, latest-x, latest-y) is a fixed point,
// so loops are covered to closure without choosing an unroll count.
function oracle(edges,ops){
  const before=Array.from({length:N},()=>vars.map(()=>new Set()));
  const after=Array.from({length:N},()=>vars.map(()=>new Set()));
  const seen=new Set(),pending=[[0,...init]];
  while(pending.length){
    const [b,x,y]=pending.pop(),signature=JSON.stringify([b,x,y]);
    if(seen.has(signature))continue;
    seen.add(signature);
    let values=[x,y];
    for(let i=0;i<2;i++)before[b][i].add(values[i]);
    values=values.map((v,i)=>ops[b].includes(vars[i])?key(b,vars[i]):v);
    for(let i=0;i<2;i++)after[b][i].add(values[i]);
    for(const next of edges[b])pending.push([next,...values]);
  }
  return {before:canonical(before),after:canonical(after),states:seen.size};
}
// Standard forward GEN/KILL fixed point. Only reachable predecessor states
// participate; a write kills all earlier definitions of that binding.
function solve(edges,ops,mutation='correct'){
  const empty=()=>Array.from({length:N},()=>vars.map(()=>new Set()));
  const before=empty(),after=empty(),reachable=Array(N).fill(false);
  const equal=(a,b)=>a.size===b.size&&[...a].every(x=>b.has(x));
  const add=(dst,src)=>{for(const x of src)dst.add(x)};
  let changed=true,iterations=0;
  while(changed){
    changed=false;
    if(++iterations>64)throw Error('nonconvergent model');
    for(let b=0;b<N;b++){
      let live=b===0||mutation==='include-unreachable';
      const input=vars.map((v,i)=>new Set(live?[init[i]]:[]));
      const pred=[];
      for(let p=0;p<N;p++)if(reachable[p]&&edges[p].includes(b))pred.push(p);
      if(pred.length)live=true;
      for(const p of mutation==='drop-join-predecessors'?pred.slice(0,1):pred)
        for(let i=0;i<2;i++)add(input[i],after[p][i]);
      const output=input.map((s,i)=>{
        if(!live)return new Set();
        if(!ops[b].includes(vars[i]))return new Set(s);
        return new Set(mutation==='omit-kill'?[...s,key(b,vars[i])]:[key(b,vars[i])]);
      });
      if(reachable[b]!==live||input.some((s,i)=>!equal(s,before[b][i]))||
         output.some((s,i)=>!equal(s,after[b][i])))changed=true;
      reachable[b]=live;
      before[b]=input;after[b]=output;
    }
    if(mutation==='single-sweep')break;
  }
  return {before:canonical(mutation==='post-write-read'?after:before),after:canonical(after),iterations};
}
const view=x=>JSON.stringify([x.before,x.after]);
const mutants=['omit-kill','single-sweep','include-unreachable','drop-join-predecessors','post-write-read'];
const witnesses=Object.fromEntries(mutants.map(x=>[x,0])),examples={};
let worlds=0,states=0,observations=0,maxIterations=0;
for(let mask=0;mask<64;mask++){
  const edges=graph(mask);
  for(const a of writes)for(const b of writes)for(const c of writes){
    const ops=[a,b,c],expected=oracle(edges,ops),actual=solve(edges,ops);
    require(view(expected)===view(actual),'reaching definition mismatch '+JSON.stringify({edges,ops}));
    worlds++;states+=expected.states;observations+=N*2*2;maxIterations=Math.max(maxIterations,actual.iterations);
    for(const m of mutants){
      if(view(solve(edges,ops,m))!==view(expected)){
        witnesses[m]++;
        if(!examples[m])examples[m]={edges,ops};
      }
    }
  }
}
require(worlds===4096&&Object.values(witnesses).every(x=>x>0),'incomplete domain or mutant not detected');
console.log(JSON.stringify({worlds,states,observations,maxIterations,witnesses,examples}));

// Ordered write-site identities and observations at every program point.
// Independent concrete event-state exploration versus a block-summary fixed
// point followed by per-event transfer. Repeated writes in one block are distinct.
function orderedAudit() {
  const sequences=[[],['x'],['y'],['x','x'],['x','y'],['y','x'],['y','y']];
  const site=(b,i)=>'b'+b+':write:'+i;
  const fresh=ops=>ops.map(row=>Array.from({length:row.length+1},()=>vars.map(()=>new Set())));
  const normalize=points=>JSON.stringify(points.map(row=>canonical(row)));
  function concrete(edges,ops) {
    const points=fresh(ops),seen=new Set(),pending=[[0,0,...init]];
    while(pending.length) {
      const [b,i,x,y]=pending.pop(),sig=JSON.stringify([b,i,x,y]);
      if(seen.has(sig))continue;
      seen.add(sig);points[b][i][0].add(x);points[b][i][1].add(y);
      if(i===ops[b].length) {
        for(const next of edges[b])pending.push([next,0,x,y]);
      } else {
        const values=[x,y];values[vars.indexOf(ops[b][i])]=site(b,i);
        pending.push([b,i+1,...values]);
      }
    }
    return {points,states:seen.size};
  }
  function abstract(edges,ops,mutant='correct') {
    const blank=()=>Array.from({length:N},()=>vars.map(()=>new Set()));
    const incoming=blank(),outgoing=blank(),live=Array(N).fill(false);
    const equal=(a,b)=>a.size===b.size&&[...a].every(x=>b.has(x));
    const id=(b,i)=>mutant==='collapse-site'?key(b,ops[b][i]):site(b,i);
    let iterations=0,changed=true;
    while(changed) {
      changed=false;if(++iterations>64)throw Error('ordered fixed point did not converge');
      for(let b=0;b<N;b++) {
        const pred=edges.map((row,p)=>live[p]&&row.includes(b)?p:-1).filter(p=>p>=0);
        const reached=b===0||pred.length>0;
        const input=vars.map((v,i)=>new Set(b===0?[init[i]]:[]));
        for(const p of pred)for(let i=0;i<2;i++)for(const d of outgoing[p][i])input[i].add(d);
        const output=input.map((s,i)=>{
          if(!reached)return new Set();
          const indices=ops[b].map((v,j)=>v===vars[i]?j:-1).filter(j=>j>=0);
          if(!indices.length)return new Set(s);
          const j=mutant==='first-write-wins'?indices[0]:indices[indices.length-1];
          return new Set([id(b,j)]);
        });
        if(live[b]!==reached||input.some((s,i)=>!equal(s,incoming[b][i]))||
           output.some((s,i)=>!equal(s,outgoing[b][i])))changed=true;
        live[b]=reached;incoming[b]=input;outgoing[b]=output;
      }
    }
    const points=fresh(ops);
    for(let b=0;b<N;b++)if(live[b]) {
      let values=incoming[b].map(s=>new Set(s));
      points[b][0]=values;
      for(let i=0;i<ops[b].length;i++) {
        const next=values.map(s=>new Set(s));
        const v=vars.indexOf(ops[b][i]);next[v]=new Set([id(b,i)]);
        points[b][i+1]=next;values=next;
      }
      if(mutant==='post-block-read')for(let i=0;i<ops[b].length;i++)points[b][i]=values;
    }
    return {points,iterations};
  }
  const mutants=['collapse-site','first-write-wins','post-block-read'];
  const witnesses=Object.fromEntries(mutants.map(m=>[m,0]));
  let worlds=0,states=0,observations=0,maxIterations=0;
  for(let mask=0;mask<64;mask++) {
    const edges=graph(mask);
    for(const a of sequences)for(const b of sequences)for(const c of sequences) {
      const ops=[a,b,c],expected=concrete(edges,ops),actual=abstract(edges,ops);
      const target=normalize(expected.points);
      require(target===normalize(actual.points),'ordered mismatch '+JSON.stringify({edges,ops}));
      worlds++;states+=expected.states;observations+=ops.reduce((n,row)=>n+2*(row.length+1),0);
      maxIterations=Math.max(maxIterations,actual.iterations);
      for(const m of mutants)if(target!==normalize(abstract(edges,ops,m).points))witnesses[m]++;
    }
  }
  require(worlds===21952&&Object.values(witnesses).every(n=>n>0),'incomplete ordered domain');
  console.log(JSON.stringify({orderedWorlds:worlds,orderedStates:states,orderedObservations:observations,maxIterations,witnesses}));
}
orderedAudit();

// Metamorphic checks: swapping non-entry block identities must preserve
// results after renaming, and adding an edge cannot remove a MAY definition.
const swap=[0,2,1];
const rename=(id)=>id.replace(/^b([012]):/,(_,b)=>'b'+swap[Number(b)]+':');
const restore=rows=>swap.map(b=>rows[b].map(ids=>ids.map(rename).sort()));
let renameChecks=0,edgeChecks=0;
for(let mask=0;mask<64;mask++){
  const edges=graph(mask);
  for(const a of writes)for(const b of writes)for(const c of writes){
    const ops=[a,b,c],base=solve(edges,ops);
    const renamed=solve(swap.map(i=>edges[i].map(j=>swap[j])),swap.map(i=>ops[i]));
    require(view(base)===view({before:restore(renamed.before),after:restore(renamed.after)}),'block renaming mismatch');
    renameChecks++;
    for(let i=0;i<possibleEdges.length;i++){
      if(mask&(1<<i))continue;
      const expanded=solve(graph(mask|(1<<i)),ops);
      for(const k of ['before','after'])for(let block=0;block<N;block++)for(let v=0;v<vars.length;v++)
        require(base[k][block][v].every(id=>expanded[k][block][v].includes(id)),'MAY edge monotonicity mismatch');
      edgeChecks++;
    }
  }
}
require(renameChecks===4096&&edgeChecks===12288,'incomplete metamorphic domain');
console.log(JSON.stringify({renameChecks,edgeChecks}));
