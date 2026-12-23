// Independent finite reference model for PR evidence classification.
// Run: node proofs/pr-evidence-model.mjs
function runModel() {
  let assertions=0, staticCases=0, coverageCases=0, admissionCases=0;
  const assert=(x,msg)=>{assertions++;if(!x)throw Error(msg);};
  const classify=(a,b,h)=>a===b&&a===h?"unchanged":b===h?"both_same_declared_change":a===b?"head_only":a===h?"base_only":"both_changed_differently";
  const obs=(s,e)=>s===null?"absent_from_declared_map":!e?"no_eligible_evidence":s.hit?"observed":"not_observed";
  const loss=(b,h,be,he)=>b!==null&&h!==null&&b.kind===h.kind&&b.symbol===h.symbol&&obs(b,be)==="observed"&&obs(h,he)==="not_observed";
  const states=[null,"A","B","C"];
  for(const a of states)for(const b of states)for(const h of states){
    staticCases++;
    const changes=[b!==a,h!==a].filter(Boolean).length;
    const expected=changes===0?"unchanged":changes===1?(b===a?"head_only":"base_only"):(new Set([b,h]).size===1?"both_same_declared_change":"both_changed_differently");
    assert(classify(a,b,h)===expected,"three-way partition");
    assert((classify(a,b,h)==="both_changed_differently")===(new Set([a,b,h]).size===3),"overlap iff three distinct states");
    assert((classify(a,b,h)==="head_only")===(classify(a,h,b)==="base_only"),"branch symmetry");
  }
  const sites=[null];
  for(const kind of ["branch","cleanup"])for(const symbol of ["f","g"])for(const hit of [false,true])sites.push({kind,symbol,hit});
  let mutants={missingExecutionAsLoss:0,removedSiteAsLoss:0,reusedIdAsLoss:0,staleHeadAccepted:0,zeroStepAccepted:0,missingApprovalAccepted:0};
  for(const b of sites)for(const h of sites)for(const be of [false,true])for(const he of [false,true]){
    if((!be&&b?.hit)||(!he&&h?.hit))continue;
    coverageCases++;
    const actual=loss(b,h,be,he);
    const expected=Boolean(be&&he&&b?.hit&&h!==null&&!h.hit&&b.kind===h.kind&&b.symbol===h.symbol);
    assert(actual===expected,"loss iff comparable eligible observations");
    assert(he||!actual,"missing execution cannot be loss");
    assert(h!==null||!actual,"removed site cannot be loss");
    const loose=Boolean(be&&b?.hit&&!h?.hit);
    if(loose&&!he&&!actual)mutants.missingExecutionAsLoss++;
    if(loose&&h===null&&!actual)mutants.removedSiteAsLoss++;
    if(loose&&he&&h!==null&&(b.kind!==h.kind||b.symbol!==h.symbol)&&!actual)mutants.reusedIdAsLoss++;
  }
  // Abstract future orchestration contract only. Nine independently supplied
  // gates model exact current refs/tree, matching compiler+config, manifest/map
  // receipt binding, executed tests, policy and authorization.
  for(let mask=0;mask<512;mask++){
    admissionCases++;
    const flags=Array.from({length:9},(_,i)=>Boolean(mask&(1<<i)));
    const admit=flags.every(Boolean);
    assert(admit===(mask===511),"all gates necessary and sufficient in abstract model");
    if(flags.filter((_,i)=>i!==1).every(Boolean)&&!admit)mutants.staleHeadAccepted++;
    if(flags.filter((_,i)=>i!==6).every(Boolean)&&!admit)mutants.zeroStepAccepted++;
    if(flags.filter((_,i)=>i!==8).every(Boolean)&&!admit)mutants.missingApprovalAccepted++;
  }
  for(const [name,n] of Object.entries(mutants))assert(n>0,"undetected mutant "+name);
  return {staticCases,coverageCases,admissionCases,assertions,mutants,scope:"bounded host reference model; not Rust execution, production merge authorization, or compiler proof"};
}
console.log(JSON.stringify(runModel(),null,2));
