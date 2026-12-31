// Standalone bounded reference; not a Rust execution or compiler proof.
// Run node formal/catch-origin-witness-v1.mjs.
function verifyCatchWitness(){
  let graphs=0,seedSets=0,queries=0,known=0,unknown=0,budgetExceeded=0;
  const mutations={trap:0,omitSeed:0,ignoreBudget:0};
  const N=3,INF=99;
  function candidate(edges,seeds,target,budget,mode=""){
    const queue=[],pred=new Map();
    for(const s of seeds){
      if(mode==="omitSeed"&&s===seeds[0])continue;
      pred.set(s,null);queue.push(s);
    }
    for(let k=0;k<queue.length;k++){
      const u=queue[k];if(u===target)break;
      for(let v=0;v<N;v++)if((edges[u][v]===1||(mode==="trap"&&edges[u][v]===2))&&!pred.has(v)){
        pred.set(v,u);queue.push(v);
      }
    }
    if(!pred.has(target))return {path:null,over:false};
    const path=[];let u=target;
    for(;;){path.push(u);const p=pred.get(u);if(p===null)break;u=p;}
    path.reverse();
    return path.length>budget&&mode!=="ignoreBudget"?{path:null,over:true}:{path,over:false};
  }
  function valid(r,edges,seeds,target,budget,dist){
    const expected=seeds.reduce((m,s)=>Math.min(m,dist[s][target]+1),INF);
    if(expected===INF)return r.path===null&&r.over===false;
    if(expected>budget)return r.path===null&&r.over===true;
    if(!r.path||r.over||r.path.length!==expected||r.path.at(-1)!==target||!seeds.includes(r.path[0]))return false;
    return r.path.every((v,i)=>i===0||edges[r.path[i-1]][v]===1);
  }
  for(let g=0;g<3**9;g++){
    graphs++;let v=g;
    const edges=Array.from({length:N},()=>Array(N).fill(0));
    for(let i=0;i<N;i++)for(let j=0;j<N;j++){edges[i][j]=v%3;v=Math.floor(v/3);}
    const dist=edges.map((row,i)=>row.map((x,j)=>i===j?0:x===1?1:INF));
    for(let k=0;k<N;k++)for(let i=0;i<N;i++)for(let j=0;j<N;j++)
      dist[i][j]=Math.min(dist[i][j],dist[i][k]+dist[k][j]);
    for(let mask=0;mask<1<<N;mask++){
      seedSets++;const seeds=[0,1,2].filter(i=>mask&(1<<i));
      for(let target=0;target<N;target++)for(let budget=1;budget<=N;budget++){
        const r=candidate(edges,seeds,target,budget);
        if(!valid(r,edges,seeds,target,budget,dist))throw Error("oracle disagreement");
        queries++;if(r.path)known++;else if(r.over)budgetExceeded++;else unknown++;
        for(const m of Object.keys(mutations))if(!valid(candidate(edges,seeds,target,budget,m),edges,seeds,target,budget,dist))mutations[m]++;
      }
    }
  }
  if(Object.values(mutations).some(n=>n===0))throw Error("undetected mutation");
  return {graphs,seedSets,queries,known,unknown,budgetExceeded,mutations};
}
console.log(JSON.stringify(verifyCatchWitness()));
