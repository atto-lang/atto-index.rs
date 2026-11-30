// Verified structural intraprocedural value slice. No source binding guesses,
// path feasibility, call result semantics, or test exclusion authorization.
import {verifySsaEvidence} from './ssa-evidence-v1.mjs';
import {projectScalarCfgViaSsa} from './scalar-cfg-ssa-bridge.mjs';
const need=(ok,message)=>{if(!ok)throw Error(message)};
const compare=(a,b)=>a<b?-1:a>b?1:0;
function slice(doc,functionId,valueId){
  const f=doc.functions.find(fn=>fn.id===functionId);
  need(f,'unknown function');
  const defs=new Map();
  f.params.forEach((p,i)=>defs.set(p.id,{id:p.id,type:p.type,kind:'parameter',index:i}));
  for(const [block,b] of f.blocks.entries()){
    for(const p of b.phis)defs.set(p.id,{id:p.id,type:p.type,kind:'phi',block,inputs:p.inputs});
    for(const [position,o] of b.ops.entries())defs.set(o.id,{...o,kind:'operation',block,position});
  }
  need(defs.has(valueId),'unknown SSA definition');
  const seen=new Set(),pending=[valueId],edges=[],origins=[],nodes=[];
  function edge(dst,src,kind,metadata){
    need(defs.has(src)&&edges.length<16384,'slice edge budget or missing operand');
    edges.push({dst,src,kind,...metadata});
    if(!seen.has(src))pending.push(src);
  }
  while(pending.length){
    const id=pending.pop();
    if(seen.has(id))continue;
    need(seen.size<4096,'slice definition budget');
    seen.add(id);
    const d=defs.get(id);
    if(d.kind==='parameter'){
      nodes.push(d);origins.push({id,kind:'parameter',index:d.index});
    }else if(d.kind==='phi'){
      nodes.push({id,type:d.type,kind:'phi',block:d.block});
      for(const input of [...d.inputs].sort((a,b)=>a.from-b.from))
        edge(id,input.id,'phi_input',{predecessor:input.from,block:d.block});
    }else if(d.op==='const'){
      nodes.push({id,type:d.type,kind:'constant',block:d.block,position:d.position,value:d.value});
      origins.push({id,kind:'constant'});
    }else if(d.op==='call'){
      // Opaque result: arguments are evaluation uses, not certified
      // causes of the returned value. Do not traverse them as origins.
      nodes.push({id,type:d.type,kind:'opaque_call_result',block:d.block,position:d.position,callee:d.callee,args:[...d.args]});
      origins.push({id,kind:'opaque_call_result',callee:d.callee});
    }else{
      nodes.push({id,type:d.type,kind:'operation',block:d.block,position:d.position,op:d.op});
      d.args.forEach((src,index)=>edge(id,src,'operand',{index}));
    }
  }
  nodes.sort((a,b)=>compare(a.id,b.id));origins.sort((a,b)=>compare(a.id,b.id));
  edges.sort((a,b)=>compare(a.dst,b.dst)||compare(a.kind,b.kind)||
    ((a.index??a.predecessor)-(b.index??b.predecessor))||compare(a.src,b.src));
  return {schema:'atto-ssa-value-slice-v1',unit:doc.unit,source_sha256:doc.source_sha256,
    declared_producer:doc.compiler,function_id:functionId,value_id:valueId,nodes,edges,origins,
    structural_valid:true,control_dependencies_included:false,interprocedural_dependencies_complete:false,
    source_binding_mapping_verified:false,path_feasibility_verified:false,producer_attested:false,
    semantic_equivalence_proved:false,merge_eligible:false,g8_certified:false};
}
export function traceSsaValue(text,expectedUnit,expectedDigest,functionId,valueId){
  verifySsaEvidence(text,expectedUnit,expectedDigest);
  return slice(JSON.parse(text),functionId,valueId);
}
// Select a native CFG value ID. Argument loads map to p<ordinal>,
// all other values to v<id>.
export function traceScalarCfgValue(doc,expectedUnit,expectedDigest,functionName,valueId){
  const {projected}=projectScalarCfgViaSsa(doc,expectedUnit,expectedDigest);
  need(Number.isSafeInteger(valueId)&&!Object.is(valueId,-0)&&valueId>=0&&valueId<65536,'invalid CFG value ID');
  const f=doc.functions.find(fn=>fn.name===functionName);
  need(f,'unknown CFG function');
  let alias='v'+valueId;
  for(const b of f.blocks)for(const o of b.ops)
    if(o.id===valueId&&o.op==='Argument')alias='p'+Number(BigInt(o.integer));
  return slice(projected,f.name+'/'+f.params.length,alias);
}
