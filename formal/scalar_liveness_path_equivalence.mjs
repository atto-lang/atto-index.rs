// Bounded independent liveness reference model. One scalar slot, three points.
// Normal-flow may-liveness only, not an ownership or destruction proof.
function verify(){
 const count=3, all=7, successors=[0,1,2,3,4,5,6]; // degree <= 2
 const bit=(i)=>1<<i;
 const reachable=(edges,starts)=>{let seen=0,front=starts;while(front){const b=front&-front;front^=b;if(seen&b)continue;seen|=b;front|=edges[Math.log2(b)]&~seen;}return seen;};
 function path(edges,starts,reads,kills){
  let seen=0,front=starts;
  while(front){const b=front&-front;front^=b;if(seen&b)continue;seen|=b;if(reads&b)return true;if(!(kills&b))front|=edges[Math.log2(b)]&~seen;}
  return false;
 }
 function fixed(edges,reach,reads,kills,mut=""){
  let input=0,output=0;
  // Least fixed point, starting with the empty solution.
  for(let rounds=0;rounds<8;rounds++){
   let nextIn=0,nextOut=0;
   for(let i=0;i<count;i++){
    const b=bit(i);if(!(reach&b)&&mut!=="unreachable")continue;
    if(edges[i]&input)nextOut|=b;
    if((mut!=="no_seed"&&(reads&b))||((nextOut&b)&&(!(kills&b)||mut==="no_kill")))nextIn|=b;
   }
   if(nextIn===input&&nextOut===output)return {input,output};
   input=nextIn;output=nextOut;
  }
  throw Error("fixed point did not converge");
 }
 let graphs=0,cases=0,pairs=0,unreachable=0,cycles=0;const mutations={};
 for(const a of successors)for(const b of successors)for(const c of successors){
  const edges=[a,b,c],reach=reachable(edges,1);graphs++;
  if(edges.some((e,i)=>e&bit(i)))cycles++;
  for(let reads=0;reads<=all;reads++)for(let kills=0;kills<=all;kills++){
   cases++;const result=fixed(edges,reach,reads,kills);let ri=0,ro=0;
   for(let i=0;i<count;i++){
    const v=bit(i);if(!(reach&v)){unreachable++;continue;}
    if(path(edges,v,reads,kills))ri|=v;
    if(path(edges,edges[i],reads,kills))ro|=v;
    pairs+=2;
   }
   if(result.input!==ri||result.output!==ro)throw Error("path/fixed-point disagreement");
   for(const m of ["no_seed","no_kill","unreachable"]){
    if(mutations[m])continue;const r=fixed(edges,reach,reads,kills,m);
    if(r.input!==ri||r.output!==ro)mutations[m]={edges,reads,kills,reach};
   }
  }
 }
 if(Object.keys(mutations).length!==3)throw Error("missing mutation control");
 return {graphs,cases,boolean_comparisons:pairs,unreachable_point_cases:unreachable,graphs_with_self_loop:cycles,mutations};
}
console.log(JSON.stringify(verify()));
