// Bounded reference model, NOT a native register allocator or compiler proof.
function admissible(s) {
  // This models a one-pointer, direct, synchronous source call only.
  return s.live && s.exclusive && s.sameAbi && s.sameDomain && s.sameRegister &&
    !s.clobber && !s.frameLocal && !s.cleanup && !s.suspends;
}
function evaluate(s, optimized) {
  // Independent transition semantics: baseline has a call frame and
  // explicit argument move; optimization drops that frame and move.
  const heap = [s.a, s.b];
  const slots = [s.pointer, s.sameRegister ? s.pointer : 1-s.pointer];
  const trace = [];
  if (!s.live || !s.exclusive || !s.sameAbi || !s.sameDomain)
    return {kind:"reject", heap, trace};
  if (s.clobber) slots[0] = 1-s.pointer;
  if (!optimized) slots[1] = s.pointer; // explicit argument copy
  else if (s.sameRegister) slots[1] = slots[0]; // physically same register
  if (s.suspends) {
    trace.push("suspend");
    if (optimized) return {kind:"stale",heap,trace};
  }
  if (optimized && s.frameLocal) return {kind:"dangling",heap,trace};
  const address = slots[1];
  let value = heap[address];
  if (s.mutable) { heap[address] = value + 1; value += 1; }
  trace.push("callee:"+address);
  if (!optimized && s.cleanup) trace.push("cleanup");
  return {kind:"return",value,heap,trace};
}
function verify() {
  const keys=["live","exclusive","sameAbi","sameDomain","sameRegister","clobber","frameLocal","cleanup","suspends","mutable"];
  let states=0,accepted=0,rejected=0,unsafeBlind=0;
  const witnesses=new Set();
  for(let mask=0; mask < 1<<keys.length; mask++){
    const flags=Object.fromEntries(keys.map((k,i)=>[k,Boolean(mask&(1<<i))]));
    for(const a of [0,41])for(const b of [0,42])for(const pointer of [0,1]){
      const s={...flags,a,b,pointer};states++;
      const base=evaluate(s,false),fast=evaluate(s,true);
      const equal=JSON.stringify(base)===JSON.stringify(fast);
      if(admissible(s)){
        accepted++;
        if(!equal || base.kind!=="return")throw Error("unsound forwarding "+JSON.stringify(s));
      }else{
        rejected++;
        if(!equal){unsafeBlind++;for(const k of ["sameRegister","clobber","frameLocal","cleanup","suspends"]){
          const good=k==="sameRegister";if(s[k]!==good && admissible({...s,[k]:good}))witnesses.add(k);
        }}
      }
    }
  }
  if(accepted!==16||states!==8192||rejected!==8176||witnesses.size!==5||unsafeBlind===0)throw Error("coverage/counterexample mismatch");
  return {states,accepted,rejected,unsafeBlind,witnesses:[...witnesses].sort()};
}
console.log(JSON.stringify(verify()));
