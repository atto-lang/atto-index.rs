// Reference semantics for typed normal-flow SSA edge assignments.
// Does not establish producer lowering, ownership, or check-elision authority.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
const requireEdge=(ok,m)=>{if(!ok)throw Error('parallel SSA: '+m)};
const valueOk=(v,t)=>t==='bool'?typeof v==='boolean':t==='int'&&typeof v==='bigint'&&v>=-(1n<<63n)&&v<(1n<<63n);
export function planParallelEdge(doc,fn,from,arm){
 requireEdge(doc&&Array.isArray(doc.functions)&&doc.functions.length<=65,'function budget');
 let blocks=0,defs=0;
 for(const f of doc.functions){
  requireEdge(f&&Array.isArray(f.blocks)&&(blocks+=f.blocks.length)<=128,'block budget');
  for(const b of f.blocks)requireEdge(b&&Array.isArray(b.ops)&&Array.isArray(b.params)&&(defs+=b.ops.length+b.params.length)<=4096,'definition budget');
 }
 requireEdge(verifyScalarCfg(doc).uses<=16384,'use budget');
 const f=doc.functions.find(x=>x.name===fn),b=f?.blocks.find(x=>x.id===from);
 requireEdge(b,'source block');
 const t=b.term;
 requireEdge((t.op==='jump'&&arm==='jump')||(t.op==='branch'&&(arm==='yes'||arm==='no')),'edge selection');
 const e=t.op==='jump'?t.edge:t[arm],target=f.blocks.find(x=>x.id===e.target);
 const slots=target.params.map((v,i)=>Object.freeze({destination:v.id,source:e.args[i],type:v.type}));
 return Object.freeze({schema:'atto-parallel-ssa-edge-v1',function:fn,from,arm,target:target.id,slots:Object.freeze(slots),evidence:'model_only',check_elision:false});
}
export function applyParallelEdge(doc,fn,from,arm,sourceValues){
 const plan=planParallelEdge(doc,fn,from,arm);
 requireEdge(sourceValues instanceof Map,'source snapshot must be Map');
 const sources=new Set(plan.slots.map(s=>s.source));
 requireEdge(sourceValues.size===sources.size&&[...sources].every(k=>sourceValues.has(k)),'exact source inventory');
 const result=plan.slots.map(s=>{
  const v=sourceValues.get(s.source);
  requireEdge(valueOk(v,s.type),'source value type/range');
  return [s.destination,v];
 });
 return {plan,bindings:new Map(result)};
}
