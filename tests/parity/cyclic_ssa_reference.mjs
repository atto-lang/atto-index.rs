// Independent bounded reference: not production CFG/SSA correspondence.
// Enumerates all four-vertex directed graphs, including self-loops.
// Dominance of reachable vertices is checked against vertex deletion.
// Edge argument transfer is simultaneous, not sequential.
function verifyCyclicSsaReference() {
  const require=(ok,why)=>{if(!ok)throw Error(why)};
  const N=4, ALL=(1<<N)-1;
  function reachable(adj,root,skip=-1){
    if(root===skip)return 0;
    const allowed=skip<0?ALL:ALL&~(1<<skip);
    let seen=1<<root,previous;
    do{previous=seen;for(let i=0;i<N;i++)if(seen&(1<<i))seen|=adj[i]&allowed}while(seen!==previous);
    return seen;
  }
  let graphs=0,fullyReachable=0,cyclicReachable=0,dominanceChecks=0,existentialMutants=0,fixedPointRounds=0;
  for(let mask=0;mask<1<<(N*N);mask++){
    const adj=Array.from({length:N},(_,i)=>(mask>>(i*N))&ALL);
    const active=reachable(adj,0), dom=Array.from({length:N},(_,i)=>i===0?1:active);
    graphs++;if(active===ALL)fullyReachable++;
    if(adj.some((a,i)=>(active&(1<<i))&&Array.from({length:N},(_,j)=>j).some(j=>(a&(1<<j))&&(reachable(adj,j)&(1<<i)))))cyclicReachable++;
    let changed,rounds=0;
    do{
      changed=false;rounds++;
      for(let v=1;v<N;v++)if(active&(1<<v)){
        let intersection=active;
        for(let u=0;u<N;u++)if((active&(1<<u))&&(adj[u]&(1<<v)))intersection&=dom[u];
        const next=intersection|(1<<v);
        require((next&dom[v])===next,"nonmonotone dominance");
        if(next!==dom[v]){dom[v]=next;changed=true}
      }
      require(rounds<=N*N+1,"nonterminating fixed point");
    }while(changed);
    fixedPointRounds+=rounds;
    for(let d=0;d<N;d++)for(let v=0;v<N;v++)if(active&(1<<v)){
      const oracle=!(reachable(adj,0,d)&(1<<v));
      require(Boolean(dom[v]&(1<<d))===oracle,"vertex removal disagreement "+mask+":"+d+":"+v);
      dominanceChecks++;
      const mutant=Boolean((active&(1<<d))&&(reachable(adj,d)&(1<<v)));
      if(mutant!==oracle)existentialMutants++;
    }
  }
  let transfers=0,sequentialMutants=0,permutationChecks=0;
  const orders=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
  for(let m=0;m<27;m++)for(let s=0;s<27;s++){
    const src=[m%3,Math.floor(m/3)%3,Math.floor(m/9)%3];
    const map=[s%3,Math.floor(s/3)%3,Math.floor(s/9)%3];
    const expected=map.map(i=>src[i]);
    for(const order of orders){
      const snapshot=src.slice(),out=src.slice(),mutant=src.slice();
      for(const i of order){out[i]=snapshot[map[i]];mutant[i]=mutant[map[i]]}
      require(out.every((x,i)=>x===expected[i]),"parallel transfer disagreement");
      if(mutant.some((x,i)=>x!==expected[i]))sequentialMutants++;
      permutationChecks++;
    }
    transfers++;
  }
  require(existentialMutants>0&&sequentialMutants>0,"missing negative controls");
  return {graphs,fullyReachable,cyclicReachable,dominanceChecks,existentialMutants,fixedPointRounds,transfers,permutationChecks,sequentialMutants};
}
console.log(JSON.stringify(verifyCyclicSsaReference()));
