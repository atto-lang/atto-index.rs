import {checkCancellationCfg} from "./resource_cfg_cancellation_v2.mjs";
// Conditional candidate rewrite; not proof of external effect facts.
export function planEarlyDrop(g,awaitBlock,facts){
 const original=checkCancellationCfg(g);
 if(original.verdict!=="accept")return {verdict:"reject",reason:"invalid_original"};
 const refuse=reason=>({verdict:"unchanged",reason});
 // These are external proof obligations, not established by this checker.
 // In particular shared quota availability and deallocation timing can be
 // observable. The caller must establish non-observation for this boundary.
 if(!facts||facts.boundary!==awaitBlock||facts.releaseTimingUnobservable!==true||facts.completeEffects!==true||!Array.isArray(facts.resources))return refuse("missing_external_evidence");
 const map=new Map(g.blocks.map(b=>[b.id,b])),b=map.get(awaitBlock);
 if(!b||b.term.op!=="await")return refuse("not_await");
 const targets=[b.term.resume,b.term.exceptional,b.term.cancel];
 const successors=t=>t.op==="await"?[t.resume,t.exceptional,t.cancel]:t.op==="goto"?[t.target]:t.op==="branch"?[t.yes,t.no]:t.op==="may_fail"?[t.normal,t.exceptional]:[];
 // Never edit a shared successor or entry block.
 if(targets.some(id=>id===g.entry||g.blocks.flatMap(x=>successors(x.term)).filter(x=>x===id).length!==1))return refuse("shared_successor");
 const rows=original.suspensions.find(s=>s.block===awaitBlock)?.retained??[];
 const retained=new Map(rows.map(r=>[r.owner,r.resource]));
 const eligible=new Set(facts.resources);
 if(eligible.size!==facts.resources.length||facts.resources.some(x=>typeof x!=="string"||!g.resources.includes(x)))return refuse("invalid_resource_evidence");
 const children=targets.map(id=>map.get(id)),prefix=[];
 for(let i=0;i<children[0].ops.length;i++){
  const op=children[0].ops[i];
  if(op.op!=="drop"||!eligible.has(retained.get(op.owner))||!children.every(c=>c.ops[i]?.op==="drop"&&c.ops[i].owner===op.owner))break;
  prefix.push({op:"drop",owner:op.owner});
 }
 if(!prefix.length)return refuse("no_common_proven_drop_prefix");
 const graph=JSON.parse(JSON.stringify(g));
 const out=new Map(graph.blocks.map(x=>[x.id,x]));
 out.get(awaitBlock).ops.push(...prefix);
 for(const id of targets)out.get(id).ops.splice(0,prefix.length);
 const validated=checkCancellationCfg(graph);
 if(validated.verdict!=="accept")return refuse("transformed_graph_rejected");
 const moved=prefix.map(x=>retained.get(x.owner));
 const after=validated.suspensions.find(s=>s.block===awaitBlock)?.retained??[];
 if(JSON.stringify(after)!==JSON.stringify(rows.filter(x=>!moved.includes(x.resource))))return refuse("census_mismatch");
 return {verdict:"candidate",scope:"conditional_explicit_cfg_rewrite",moved,graph};
}
