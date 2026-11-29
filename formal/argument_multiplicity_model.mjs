// Compare consuming multiset counters with independent sorted expansions.
function model(){
  const keys=['f#g0','f#g1','g#g0'];
  const lists=[[]];
  for(let n=1;n<=4;n++){
    const prior=lists.filter(a=>a.length===n-1);
    for(const a of prior)for(const k of keys)lists.push([...a,k]);
  }
  let cases=0,admitted=0;
  for(const expected of lists)for(const actual of lists){
    const counts=new Map();
    for(const k of expected)counts.set(k,(counts.get(k)||0)+1);
    let valid=true;
    for(const k of actual){
      const n=counts.get(k)||0;
      if(n===0){valid=false;break;}
      counts.set(k,n-1);
    }
    valid=valid&&[...counts.values()].every(n=>n===0);
    const oracle=JSON.stringify([...expected].sort())===JSON.stringify([...actual].sort());
    if(valid!==oracle)throw Error('multiplicity disagreement');
    cases++;admitted+=Number(valid);
  }
  return {cases,admitted,rejected:cases-admitted};
}
console.log(JSON.stringify(model()));
