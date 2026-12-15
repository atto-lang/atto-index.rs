// Abstract history classification contract, not production refinement.
function historyModel(){
 const states=[null,...[0,1].flatMap(blob=>[0,1].map(mode=>({blob,mode})))];
 const inverse={absent:"absent",unchanged:"unchanged",added:"deleted",deleted:"added",content:"content",mode:"mode",content_and_mode:"content_and_mode"};
 const classify=(a,b)=>a===null?(b===null?"absent":"added"):b===null?"deleted":a.blob===b.blob?(a.mode===b.mode?"unchanged":"mode"):(a.mode===b.mode?"content":"content_and_mode");
 let cases=0,denied=0; const counts={};
 for(const a of states)for(const b of states)for(const direct of [false,true]){
   const actual=direct?classify(a,b):"denied";
   if(!direct){if(actual!=="denied")throw Error("non-parent admitted");denied++}
   else{
      if(inverse[actual]!==classify(b,a))throw Error("inverse mismatch");
      if((actual==="unchanged")!==Boolean(a&&b&&a.blob===b.blob&&a.mode===b.mode))throw Error("unchanged mismatch");
      if((actual==="absent")!==(a===null&&b===null))throw Error("absence mismatch");
      counts[actual]=(counts[actual]??0)+1;
   }
   cases++;
 }
 if(cases!==50||denied!==25||Object.keys(counts).length!==7)throw Error("coverage");
 return {cases,denied,counts};
}
console.log(JSON.stringify(historyModel()));
