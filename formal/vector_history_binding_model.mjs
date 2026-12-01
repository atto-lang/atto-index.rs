// Finite reference for history receipt binding and profile isolation.
function check(){
 let states=0,accepted=0,weak=0;
 for(let changed of [false,true])for(let edge of ["none","correct","wrong"])
 for(let parent of [false,true])for(let source of [false,true])for(let scope of [false,true]){
   const ok=parent&&source&&scope&&(changed?edge==="correct":edge==="none");
   const oracle=JSON.stringify([parent,source,scope,edge])===JSON.stringify([true,true,true,changed?"correct":"none"]);
   if(ok!==oracle)throw Error("binding disagreement");
   if(ok)accepted++;
   if((changed?edge!=="none":edge==="none")&&!ok)weak++;
   states++;
 }
 if(states!==48||accepted!==2||weak!==22)throw Error(JSON.stringify({states,accepted,weak}));
 return {states,accepted,weak};
}
console.log(JSON.stringify(check()));
