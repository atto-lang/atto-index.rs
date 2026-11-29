// Bounded closed-scalar call/flow endpoint reference model, not an SSA proof.
function edgeModel(){
  const fns=['f/1','g/2'],guards=[null,'f/1/g0','f/1/g1'],reads=['f/1#a@0','f/1#b@0','g/2#x@0'];
  let total=0,admitted=0;
  for(const callee of fns)for(const guard of guards)for(const direct of [false,true])for(const src of reads.slice(0,2)){
    let args=Array.from({length:callee==='f/1'?1:2},(_,i)=>({reads:i===0?[src]:[],direct:i===0&&direct}));
    const call={fn:'f/1',callee,guard,args};
    const knownReturns=new Set([JSON.stringify([call.fn,call.guard,callee+'#return'])]);
    const knownArgs=new Set(args.flatMap((a,i)=>a.reads.map(r=>JSON.stringify([call.fn,call.guard,callee+'#param'+i,r,a.direct]))));
    for(const fg of guards)for(const owner of fns)for(const source of [...reads,...fns.map(f=>f+'#return'),'absent/0#return'])for(const dest of [...reads,...fns.map(f=>f+'#return'),...fns.flatMap(f=>[0,1,2].map(i=>f+'#param'+i))])for(const rel of ['COPIED_FROM','DERIVED_FROM','RETURNED_FROM','PASSED_AS','PASSED_DERIVED','OTHER']){
      const binding=s=>reads.includes(s)&&s.startsWith(owner+'#');
      const localDst=binding(dest)||dest===owner+'#return';
      let got=false;
      if(rel==='COPIED_FROM'||rel==='DERIVED_FROM')got=binding(source)&&localDst;
      if(rel==='RETURNED_FROM')got=localDst&&knownReturns.has(JSON.stringify([owner,fg,source]));
      if(rel==='PASSED_AS'||rel==='PASSED_DERIVED')got=binding(source)&&knownArgs.has(JSON.stringify([owner,fg,dest,source,rel==='PASSED_AS']));
      // Independent relational witness enumeration, rather than indexed lookup.
      const local=reads.filter(r=>r.split('#')[0]===owner),targets=[...local,owner+'#return'];
      let expected=false;
      if(['COPIED_FROM','DERIVED_FROM'].includes(rel))expected=local.includes(source)&&targets.includes(dest);
      if(owner===call.fn&&fg===call.guard){
        if(rel==='RETURNED_FROM')expected=targets.includes(dest)&&source===call.callee+'#return';
        if(['PASSED_AS','PASSED_DERIVED'].includes(rel))expected=local.includes(source)&&call.args.some((a,i)=>dest===call.callee+'#param'+i&&a.reads.includes(source)&&a.direct===(rel==='PASSED_AS'));
      }
      if(got!==expected)throw Error(JSON.stringify({call,owner,fg,source,dest,rel,got,expected}));
      total++;admitted+=Number(got);
    }
  }
  return {total,admitted,rejected:total-admitted};
}
console.log(JSON.stringify(edgeModel()));
