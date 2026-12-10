// Independent bounded parallel-copy reference; not proof of compiler lowering.
function checkEdgeTransfers(){
 let worlds=0,assertions=0,sequentialWitnesses=0,aliasWitnesses=0;
 for(let n=1;n<=4;n++){
  for(let m=0;m<n**n;m++){
   let z=m;const mapping=Array.from({length:n},()=>{let v=z%n;z=Math.floor(z/n);return v});
   for(let k=0;k<3**n;k++){
    let q=k;const before=Array.from({length:n},()=>{let v=q%3-1;q=Math.floor(q/3);return v});
    const expected=mapping.map(i=>before[i]);
    let actual=before.slice();const incoming=mapping.map(i=>actual[i]);for(let j=0;j<n;j++)actual[j]=incoming[j];
    let reverse=before.slice();for(let j=n-1;j>=0;j--)reverse[j]=incoming[j];
    for(let j=0;j<n;j++){if(actual[j]!==expected[j]||reverse[j]!==expected[j])throw Error("snapshot semantics");assertions+=2;}
    let sequential=before.slice();for(let j=0;j<n;j++)sequential[j]=sequential[mapping[j]];
    if(sequential.some((v,i)=>v!==expected[i]))sequentialWitnesses++;
    if(new Set(mapping).size<n&&new Set(expected).size>1)aliasWitnesses++;
    worlds++;
   }
  }
 }
 return {worlds,assertions,sequentialWitnesses,aliasWitnesses};
}
console.log(JSON.stringify(checkEdgeTransfers()));
