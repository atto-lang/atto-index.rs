// Finite independent oracle for four-revision impact, not Rust execution.
function verify() {
  const edges = [[0,1],[0,2],[1,0],[1,2],[2,0],[2,1]]; // callee -> caller
  const bfs = (mask, roots) => {
    let seen = roots;
    const queue = [0,1,2].filter(i => roots & (1 << i));
    for (let i=0;i<queue.length;i++) {
      for (let k=0;k<edges.length;k++) {
        const [a,b]=edges[k];
        if ((mask & (1<<k)) && a===queue[i] && !(seen & (1<<b))) {
          seen |= 1<<b; queue.push(b);
        }
      }
    }
    return seen;
  };
  // Matrix transitive closure is independent of worklist traversal.
  const oracle = (mask, roots) => {
    const r = Array.from({length:3},(_,a)=>Array.from({length:3},(_,b)=>a===b));
    edges.forEach(([a,b],i)=>{if(mask & (1<<i)) r[a][b]=true;});
    for(let k=0;k<3;k++)for(let i=0;i<3;i++)for(let j=0;j<3;j++)r[i][j] ||= r[i][k] && r[k][j];
    let result=0;
    for(let j=0;j<3;j++) if([0,1,2].some(i=>(roots&(1<<i)) && r[i][j]))result|=1<<j;
    return result;
  };
  let graphCases=0, oldOnlyMisses=0, candidateOnlyMisses=0, candidateSeedMisses=0, unitCases=0;
  const check = (condition, label) => { if(!condition) throw Error(label); };
  // The union of ancestor/base/head edges is arbitrary; enumerate it,
  // the candidate graph, prior seeds and new candidate-specific seeds.
  for(let previous=0;previous<64;previous++)for(let candidate=0;candidate<64;candidate++)
  for(let roots=0;roots<8;roots++)for(let extra=0;extra<8;extra++){
    const all=bfs(previous|candidate,roots|extra);
    check(all===oracle(previous|candidate,roots|extra),"oracle agreement");
    check((bfs(previous,roots)&all)===bfs(previous,roots),"monotonic old impact");
    check((all&(roots|extra))===(roots|extra),"seed inclusion");
    if(bfs(previous,roots|extra)!==all)oldOnlyMisses++;
    if(bfs(candidate,roots|extra)!==all)candidateOnlyMisses++;
    if(bfs(previous|candidate,roots)!==all)candidateSeedMisses++;
    graphCases++;
  }
  // None represents a deleted or absent unit; A/B/C are distinct blob IDs.
  const states=[null,"A","B","C"];
  for(const a of states)for(const b of states)for(const h of states)for(const m of states){
    const seed = a!==b || a!==h || b!==m || h!==m;
    check(seed===(new Set([a,b,h,m]).size!==1),"seed iff unit changes somewhere");
    check(seed===(a!==h||a!==b||h!==m||b!==m),"parent symmetry");
    unitCases++;
  }
  check(oldOnlyMisses>0 && candidateOnlyMisses>0 && candidateSeedMisses>0,"mutation sensitivity");
  return {graphCases,unitCases,oldOnlyMisses,candidateOnlyMisses,candidateSeedMisses,
    scope:"three-node finite graph model; declared edges only; no Rust execution, compiler completeness, or semantic proof"};
}
console.log(JSON.stringify(verify()));
