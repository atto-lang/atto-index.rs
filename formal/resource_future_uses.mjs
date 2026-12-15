import {checkCancellationCfg} from "./resource_cfg_cancellation_v2.mjs";
// HOST_ONLY: explicit CFG reachability, not authenticated compiler evidence or early-drop permission.
export function resourceFutureUses(g){
 const verified=checkCancellationCfg(g);
 if(verified.verdict!=="accept")return verified;
 const blocks=new Map(g.blocks.map(b=>[b.id,b]));
 const succ=t=>t.op==="await"?[t.resume,t.exceptional,t.cancel]:t.op==="goto"?[t.target]:t.op==="branch"?[t.yes,t.no]:t.op==="may_fail"?[t.normal,t.exceptional]:[];
 const local=new Map(),entry=new Map([[g.entry,{owners:{},loans:{}}]]),queue=[g.entry];
 // Reconstruct resource identity at each use, not merely the owner variable name.
 // The validated checker already proved exact state joins and single-use identities.
 for(let at=0;at<queue.length;at++){
  const id=queue[at],b=blocks.get(id),s=entry.get(id);
  const owners=new Map(Object.entries(s.owners)),loans=new Map(Object.entries(s.loans));
  const uses=new Set(),drops=new Set();
  for(const o of b.ops){
   if(o.op==="alloc")owners.set(o.owner,o.resource);
   else if(o.op==="move"){const r=owners.get(o.from);uses.add(r);owners.delete(o.from);owners.set(o.to,r);}
   else if(o.op==="borrow"){const r=owners.get(o.owner);uses.add(r);loans.set(o.loan,r);}
   else if(o.op==="read")uses.add(owners.get(o.owner));
   else if(o.op==="write")uses.add(loans.get(o.loan));
   else if(o.op==="end"){uses.add(loans.get(o.loan));loans.delete(o.loan);}
   else if(o.op==="drop"){drops.add(owners.get(o.owner));owners.delete(o.owner);}
   else throw Error("unexpected validated operation");
  }
  if(uses.has(undefined)||drops.has(undefined))throw Error("resource identity reconstruction");
  local.set(id,{uses,drops});
  for(const next of succ(b.term))if(!entry.has(next)){entry.set(next,{owners:Object.fromEntries(owners),loans:Object.fromEntries(loans)});queue.push(next);}
 }
 // Least fixed point of future use and destruction reachability. No kills
 // needed for single-use resource identities: accepted CFGs cannot reuse one.
 // At each suspension intersect with the independently validated live census.
 const future=new Map([...local].map(([id,v])=>[id,{uses:new Set(v.uses),drops:new Set(v.drops)}]));
 let changed=true,passes=0;
 while(changed){
  changed=false;passes++;
  if(passes>2*g.blocks.length*g.resources.length+2)throw Error("fixed point budget");
  for(const b of g.blocks)for(const next of succ(b.term))for(const kind of ["uses","drops"]){
   const dst=future.get(b.id)[kind];
   for(const r of future.get(next)[kind])if(!dst.has(r)){dst.add(r);changed=true;}
  }
 }
 const suspensions=verified.suspensions.map(s=>{
  const t=blocks.get(s.block).term;
  const retained=s.retained.map(r=>{
   const paths={};
   for(const [kind,id] of [["resume",t.resume],["exceptional",t.exceptional],["cancel",t.cancel]]){
    const f=future.get(id);paths[kind]={use:f.uses.has(r.resource),drop:f.drops.has(r.resource)};
   }
   return {...r,paths,cleanupOnly:Object.values(paths).every(x=>!x.use)&&Object.values(paths).some(x=>x.drop)};
  });
  return {block:s.block,retained};
 });
 return {verdict:"accept",scope:"explicit_resource_future_use_and_drop_reachability",suspensions};
}
