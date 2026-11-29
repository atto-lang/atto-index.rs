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
