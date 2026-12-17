// Bounded abstract reference; NOT production Rust, SQL, crash, or compiler execution.
function verify() {
  // Abstract two-unit transaction with generation CAS and identity-wide replacement.
  // Values: 0 absent, 1 and 2 distinct fact revisions. Identity: 0 or 1.
  // Fault 1/2 after unit mutation, 3 before publication. No database or compiler.
  const stats={cases:0,commits:0,rejections:0,rollbacks:0,noops:0,mutants:{}};
  const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
  const model=(old,ops,id,base,fault,mutant="")=>{
    if(base!==old.g && mutant!=="ignoreCAS")return old;
    if(id!==old.id && old.u.some((v,i)=>v!==0&&ops[i]===-1) && mutant!=="partialIdentity")return old;
    if(ops.some((op,i)=>op===0&&old.u[i]===0))return old;
    const next={g:old.g,id:old.id,u:old.u.slice()};
    for(let i=0;i<2;i++){
      if(ops[i]!==-1)next.u[i]=ops[i];
      if(fault===i+1)return mutant==="partialWrite"?next:old;
    }
    if(fault===3)return mutant==="partialWrite"?next:old;
    if(same(next.u,old.u)&&id===old.id)return old;
    return {g:old.g+1,id,u:next.u};
  };
  for(let a=0;a<3;a++)for(let b=0;b<3;b++)for(let oldId=0;oldId<2;oldId++)
  for(let x=-1;x<3;x++)for(let y=-1;y<3;y++)for(let id=0;id<2;id++)
  for(const base of [6,7,8])for(let fault=0;fault<4;fault++){
    const old={g:7,id:oldId,u:[a,b]},ops=[x,y];
    const missingDeletion=(x===0&&a===0)||(y===0&&b===0);
    const incomplete=id!==oldId&&((a!==0&&x===-1)||(b!==0&&y===-1));
    const expectedUnits=[x===-1?a:x,y===-1?b:y];
    const valid=base===7&&!missingDeletion&&!incomplete;
    let want=old;
    if(!valid)stats.rejections++;
    else if(fault)stats.rollbacks++;
    else if(id===oldId&&same(old.u,expectedUnits))stats.noops++;
    else{want={g:8,id,u:expectedUnits};stats.commits++;}
    const actual=model(old,ops,id,base,fault);
    if(!same(actual,want))throw Error("oracle mismatch");
    for(const m of ["ignoreCAS","partialIdentity","partialWrite"])
      if(!same(model(old,ops,id,base,fault,m),want))stats.mutants[m]=(stats.mutants[m]||0)+1;
    stats.cases++;
  }
  for(const m of ["ignoreCAS","partialIdentity","partialWrite"])if(!stats.mutants[m])throw Error("surviving mutant "+m);
  if(stats.cases!==6912)throw Error("inventory");
  return stats;
}
console.log(JSON.stringify(verify()));
