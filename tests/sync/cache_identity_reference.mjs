// Finite abstract cache-identity reference, not canonical wire encoding or a compiler qualification.
function cacheIdentityReference() {
  const producers=["rs","java","llvm","forge","wasm","net","cranelift","js"];
  const keys=["repository","path","source","producer","compiler","target","profile","dependency"];
  const values=[["A","B"],["src/a.atto","src/b.atto"],["s0","s1"],producers,["c0","c1"],["t0","t1"],["p0","p1"],["d0","d1"]];
  const states=[];
  function build(index,state){if(index===keys.length){states.push(state);return;}for(const x of values[index])build(index+1,{...state,[keys[index]]:x});}
  build(0,{});
  const assert=(v,msg)=>{if(!v)throw Error(msg)};
  const identity=(a,omit)=>JSON.stringify(keys.filter(k=>k!==omit).map(k=>a[k]));
  const cache=new Map();
  for(const s of states){const k=identity(s);assert(!cache.has(k),"identity collision");cache.set(k,s);}
  const admits=(stored,requested)=>keys.every(k=>typeof stored[k]==="string"&&stored[k].length>0&&typeof requested[k]==="string"&&requested[k].length>0)&&identity(stored)===identity(requested);
  let comparisons=0,accepted=0,crossProducer=0,missing=0,mutants=0;
  for(const a of states){
    for(const b of states){
      const actual=admits(a,b);
      const expected=keys.every(k=>a[k]===b[k]);
      assert(actual===expected,"admission mismatch");
      if(actual)accepted++;
      if(a.producer!==b.producer){crossProducer++;assert(!actual,"cross producer reuse");}
      comparisons++;
    }
    for(const k of keys){const b={...a};delete b[k];assert(!admits(a,b),"missing identity admitted");missing++;}
  }
  const seed=states[0];
  for(const k of keys){const b={...seed,[k]:values[keys.indexOf(k)][1]};assert(identity(seed,k)===identity(b,k)&&!admits(seed,b),"omission witness missing");mutants++;}
  return {producers:producers.length,states:states.length,comparisons,accepted,crossProducer,missing,mutants};
}
console.log(JSON.stringify(cacheIdentityReference()));
