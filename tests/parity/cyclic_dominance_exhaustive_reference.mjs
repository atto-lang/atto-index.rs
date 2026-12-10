// Independent finite graph oracle. No production implementation correspondence claim.
function auditDominance(){
 let graphs=0,reachable=0,pairs=0,mutants=0,cyclic=0;
 for(let n=1;n<=4;n++){
  const edges=[];for(let i=0;i<n;i++)for(let j=1;j<n;j++)edges.push([i,j]);
  for(let mask=0;mask<2**edges.length;mask++){
   graphs++;let succ=Array.from({length:n},()=>[]),pred=Array.from({length:n},()=>[]);
   for(let k=0;k<edges.length;k++)if(mask&(1<<k)){let [i,j]=edges[k];succ[i].push(j);pred[j].push(i);}
   const all=(1<<n)-1;
   function reach(d=-1){let seen=d===0?0:1;for(let t=0;t<n;t++)for(let i=0;i<n;i++)if(seen&(1<<i))for(const j of succ[i])if(j!==d)seen|=1<<j;return seen}
   if(reach()!==all)continue;reachable++;
   let dom=Array(n).fill(all);dom[0]=1;
   for(let t=0;t<=n*n;t++){let next=dom.map((v,i)=>i===0?1:pred[i].reduce((acc,p)=>acc&dom[p],all)|(1<<i));if(next.every((v,i)=>v===dom[i]))break;if(t===n*n)throw Error("nonconvergence");dom=next;}
   let hasCycle=false;for(let i=0;i<n;i++)for(let j of succ[i])if(dom[i]&(1<<j))hasCycle=true;if(hasCycle)cyclic++;
   let wrong=false;for(let d=0;d<n;d++){let s=reach(d);for(let v=0;v<n;v++){const expected=!(s&(1<<v));if(Boolean(dom[v]&(1<<d))!==expected)throw Error("dominance");pairs++;if(Boolean((1|1<<v)&(1<<d))!==expected)wrong=true;}}if(wrong)mutants++;
  }
 }
 return {graphs,reachable,pairs,cyclic,mutants};
}
console.log(JSON.stringify(auditDominance()));
