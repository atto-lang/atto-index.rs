// Finite reference model of the typed correspondence policy, not compiler proof.
function exercise(){
 const kinds=["function","region","error","cleanup","branch","ownership","resource","actor","condition","cancellation"];
 const states=["none","wrong_key","wrong_unit","wrong_position","rejected","orphan","function","site","binding","guard"];
 function admits(k,s){return (k==="function"&&s==="function")||((k==="region"||k==="error")&&s==="site");}
 function candidate(k,s,mut){if(mut==="kind")return ["function","site","binding","guard"].includes(s);if(mut==="owner"&&s==="orphan")return k==="region"||k==="error";if(mut==="rejected"&&s==="rejected")return k==="function";return admits(k,s);}
 let cases=0,mutants={kind:0,owner:0,rejected:0,ambiguity:0};
 for(const k of kinds)for(const a of states)for(const b of states)for(const c of states){
  const rs=[a,b,c];const count=rs.filter(s=>admits(k,s)).length;const expected=count===0?"unmapped":count===1?"matched":"ambiguous";
  function impl(mut){const n=rs.filter(s=>candidate(k,s,mut)).length;return n===0?"unmapped":n===1||mut==="ambiguity"?"matched":"ambiguous";}
  if(impl("")!==expected)throw Error("policy mismatch");cases++;
  for(const m of Object.keys(mutants))if(impl(m)!==expected)mutants[m]++;
 }
 for(const n of Object.values(mutants))if(!n)throw Error("undetected mutant");
 return {cases,mutants};
}
console.log(JSON.stringify(exercise()));
