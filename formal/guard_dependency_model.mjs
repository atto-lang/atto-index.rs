// Bounded independent reference model: Kahn versus transitive closure.
function model() {
  let total=0, acyclic=0;
  for(let n=1;n<=4;n++) for(let mask=0;mask<2**(n*n);mask++){
    const deps=Array.from({length:n},(_,i)=>Array.from({length:n},(_,j)=>j).filter(j=>mask&(1<<(i*n+j))));
    const remaining=deps.map(d=>d.length), reverse=Array.from({length:n},()=>[]);
    deps.forEach((d,i)=>d.forEach(j=>reverse[j].push(i)));
    const ready=remaining.flatMap((d,i)=>d===0?[i]:[]);
    let visited=0;while(ready.length){const i=ready.pop();visited++;for(const j of reverse[i])if(--remaining[j]===0)ready.push(j);}
    // Independent oracle: transitive closure, a diagonal entry iff a cycle exists.
    const reach=Array.from({length:n},(_,i)=>Array.from({length:n},(_,j)=>deps[i].includes(j)));
    for(let k=0;k<n;k++)for(let i=0;i<n;i++)for(let j=0;j<n;j++)reach[i][j] ||= reach[i][k]&&reach[k][j];
    const oracle=reach.every((r,i)=>!r[i]);
    if((visited===n)!==oracle)throw Error(`n=${n} mask=${mask}`);
    total++;acyclic+=Number(oracle);
  }
  return {total,acyclic,cyclic:total-acyclic};
}
console.log(JSON.stringify(model()));
