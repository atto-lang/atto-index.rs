// Finite reference model; not native Rust execution.
function runModel(){
 const nodes=[0,1,2],pairs=nodes.flatMap(x=>nodes.map(y=>[x,y]));
 let cases=0,checks=0,oldOnlyCounterexamples=0,newOnlyCounterexamples=0;
 function eq(x,y){checks++;if(x!==y)throw Error("model discrepancy");}
 function closure(roots,edges){
  const seen=new Set(roots),queue=[...roots];
  for(let i=0;i<queue.length;i++)for(const [caller,callee] of edges)
   if(callee===queue[i]&&!seen.has(caller)){seen.add(caller);queue.push(caller);}
  return [...seen].sort().join(",");
 }
 const graphs=Array.from({length:512},(_,mask)=>pairs.filter((_,i)=>mask&(1<<i)));
 for(let a=0;a<512;a++)for(let b=0;b<512;b++){
  const union=graphs[a|b],reach=nodes.map(i=>nodes.map(j=>i===j||union.some(([x,y])=>x===i&&y===j)));
  for(const k of nodes)for(const i of nodes)for(const j of nodes)reach[i][j] ||= reach[i][k]&&reach[k][j];
  for(let mask=0;mask<8;mask++){
   cases++;
   const roots=nodes.filter(i=>mask&(1<<i)),expected=nodes.filter(i=>roots.some(j=>reach[i][j])).join(",");
   eq(closure(roots,union),expected);
   if(closure(roots,graphs[a])!==expected)oldOnlyCounterexamples++;
   if(closure(roots,graphs[b])!==expected)newOnlyCounterexamples++;
  }
 }
 eq(oldOnlyCounterexamples>0,true);eq(newOnlyCounterexamples>0,true);
 return {cases,checks,oldOnlyCounterexamples,newOnlyCounterexamples};
}
console.log(JSON.stringify(runModel()));
