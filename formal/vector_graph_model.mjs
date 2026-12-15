// Independent finite directed graph reference; not production refinement.
function runGraphModel(){
  const pairs=[];for(let a=0;a<3;a++)for(let b=0;b<3;b++)if(a!==b)pairs.push([a,b]);
  let cases=0,overflows=0;
  function require(ok){if(!ok)throw Error("graph model invariant failed")}
  for(let code=0;code<729;code++){
    const edges=pairs.map(([a,b],i)=>[a,b,Math.floor(code/3**i)%3]).filter(e=>e[2]);
    for(let anchor=0;anchor<3;anchor++)for(let depth=0;depth<=3;depth++)for(const include of [false,true]){
      const admitted=edges.filter(e=>include||e[2]===1);
      const queue=[[anchor,0,false]],seen=new Set([anchor]),visits=[];
      for(let i=0;i<queue.length;i++){
        const [a,d,s]=queue[i];if(d)visits.push([a,d,s]);if(d===depth)continue;
        const outgoing=admitted.filter(e=>e[0]===a).sort((x,y)=>x[2]-y[2]||x[1]-y[1]);
        for(const [,b,t] of outgoing)if(!seen.has(b)){seen.add(b);queue.push([b,d+1,s||t===2])}
      }
      const distances=new Map([[anchor,0]]);let frontier=new Set([anchor]);
      for(let d=1;d<=depth;d++){frontier=new Set(admitted.filter(e=>frontier.has(e[0])&&!distances.has(e[1])).map(e=>e[1]));for(const n of frontier)distances.set(n,d)}
      require(visits.length===distances.size-1&&visits.every(([a,d,s])=>a!==anchor&&distances.get(a)===d&&(include||!s)));
      for(let limit=1;limit<=3;limit++){cases++;if(visits.length>limit)overflows++}
    }
  }
  require(cases===52488&&overflows===5589);
  return {cases,overflows};
}
console.log(JSON.stringify(runGraphModel()));
