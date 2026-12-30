// Finite abstract admission contract, not Rust refinement.
function model(){
 let states=0,admitted=0,weak=0;
 const kinds=["call","builtin","spawn","send"], certainties=["EXACT","MAY","UNKNOWN"], targets=["local","missing","qualified","builtin","self"];
 for(const kind of kinds)for(const certainty of certainties)for(const target of targets)for(const sourceBound of [false,true])for(const accepted of [false,true])for(const ownerKnown of [false,true]){
  const result=sourceBound&&accepted&&ownerKnown&&kind==="call"&&certainty==="EXACT"&&target==="local";
  const expected=JSON.stringify([kind,certainty,target,sourceBound,accepted,ownerKnown])===JSON.stringify(["call","EXACT","local",true,true,true]);
  if(result!==expected)throw Error("admission mismatch");
  if(result)admitted++;
  if(kind==="call"&&target==="local"&&!result)weak++;
  states++;
 }
 if(states!==480||admitted!==1||weak!==23)throw Error("cardinality mismatch");
 return {states,admitted,weak};
}
console.log(JSON.stringify(model()));
