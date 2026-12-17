import {checkCancellationCfg} from "./resource_cfg_cancellation_v2.mjs";
// Host analysis of explicit validated owner slots; not a destruction legality proof.
export function futureUse(g){
 const v=checkCancellationCfg(g);
 if(v.verdict!=="accept")return v;
 const map=new Map(g.blocks.map(b=>[b.id,b]));
 const successors=t=>t.op==="await"?[t.resume,t.exceptional,t.cancel]:t.op==="goto"?[t.target]:t.op==="branch"?[t.yes,t.no]:t.op==="may_fail"?[t.normal,t.exceptional]:[];
 const rows=[];
 for(const s of v.suspensions)for(const r of s.retained){
  // Owner slot reuse or movement is conservatively treated as an observation.
  // Drops end this path; other operations on the tracked owner are uses.
  const seed=new Set(),edges=new Map();
  for(const b of g.blocks){
   let use=false,kill=false;
   for(const o of b.ops){
    if(o.op==="drop"&&o.owner===r.owner){kill=true;break;}
    if(o.owner===r.owner||o.from===r.owner||o.to===r.owner){use=true;break;}
   }
   if(use)seed.add(b.id);
   edges.set(b.id,use||kill?[]:successors(b.term));
  }
  const live=new Set(seed);let changed=true;
  while(changed){changed=false;for(const [id,es] of edges)if(!live.has(id)&&es.some(x=>live.has(x))){live.add(id);changed=true;}}
  const t=map.get(s.block).term;
  rows.push({block:s.block,resource:r.resource,owner:r.owner,mayUseAfter:successors(t).some(x=>live.has(x))});
 }
 return {verdict:"accept",scope:"conservative_owner_slot_future_use",rows};
}
