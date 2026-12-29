// Independent bounded loop semantics reference; not production compiler correspondence.
function verifyLoopReference(){
  const require=(p,m)=>{if(!p)throw Error(m)};
  // A simple bounded counter + pair of loop-carried values.
  // Budget is number of backedge transitions, not wall-clock runtime.
  function execute(n,a,b,budget,mode){
    let i=n,x=a,y=b,steps=0;
    while(i>0){
      if(steps===budget) return {status:"budget",steps,i,x,y};
      if(mode==="sequential"){x=y;y=x;} else {[x,y]=[y,x];}
      i--;steps++;
    }
    return {status:"ok",steps,i,x,y};
  }
  let cases=0,completed=0,denied=0,checks=0,seq=0,zeroTrip=0,offByOne=0;
  for(let n=0;n<=32;n++)for(let budget=0;budget<=32;budget++)
    for(let a=-2;a<=2;a++)for(let b=-2;b<=2;b++){
      const steps=Math.min(n,budget),want={status:n<=budget?"ok":"budget",steps,i:n-steps,x:steps%2?b:a,y:steps%2?a:b};
      const actual=execute(n,a,b,budget,"parallel");
      for(const k of Object.keys(want)){require(actual[k]===want[k],"mismatch "+k);checks++;}
      if(actual.status==="ok")completed++;else denied++;
      if(!n){require(actual.steps===0&&actual.x===a&&actual.y===b,"zero trip");zeroTrip++;checks++}
      const bad=execute(n,a,b,budget,"sequential");
      if(bad.x!==want.x||bad.y!==want.y)seq++;
      // A <= guard on the fuel count admits one extra backedge.
      const over=execute(n,a,b,budget+1,"parallel");
      if(over.steps!==actual.steps)offByOne++;
      cases++;
    }
  require(seq>0&&offByOne>0,"negative controls missing");
  return {cases,completed,denied,checks,seq,zeroTrip,offByOne};
}
console.log(JSON.stringify(verifyLoopReference()));
