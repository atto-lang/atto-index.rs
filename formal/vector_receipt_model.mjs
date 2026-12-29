// Abstract immutable producer receipt equality model; not Rust execution.
function model(){
 const rows=[]; for(const source of [0,1])for(const fact of [0,1])for(const compiler of [0,1])for(const version of [0,1])for(const rev of [null,0,1])for(const edges of [0,1])rows.push([source,fact,compiler,version,rev,edges]);
 let cases=0,identical=0,oldMiss=0,emptyMiss=0;
 for(const old of rows)for(const next of rows){
  const allowed=JSON.stringify(old)===JSON.stringify(next);
  const same=old.every((x,i)=>x===next[i]);if(allowed!==same)throw Error("bad receipt equality");
  const legacy=old[0]===next[0]&&old[5]===next[5]&&(!old[5]||old[1]===next[1]);
  if(allowed)identical++;if(legacy&&!allowed){oldMiss++;if(!old[5])emptyMiss++}
  cases++;
 }
 return {cases,identical,oldMiss,emptyMiss};
}
const result=model();
if(result.cases!==9216||result.identical!==96||result.oldMiss!==1632||result.emptyMiss!==1104)throw Error(JSON.stringify(result));
console.log(JSON.stringify(result));
