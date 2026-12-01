// Independent secondary check of the overlapping normal-flow scalar CFG
// profile. The primary atto-index-scalar-cfg-v1 wire format is unchanged.
import {verifyScalarCfg} from '../formal/scalar_cfg_checker.mjs';
import {verifySsaEvidence} from './ssa-evidence-v1.mjs';
const need=(ok,msg)=>{if(!ok)throw Error(msg)};
const binary=new Map([
  ['CheckedAdd','checked_add'],['CheckedSubtract','checked_sub'],['CheckedMultiply','checked_mul'],
  ['CheckedDivide','checked_div'],
  ['EqualI64','eq'],['EqualBool','eq'],['NotEqualI64','ne'],['NotEqualBool','ne'],
  ['LessThanI64','lt'],['LessThanOrEqualI64','le'],['GreaterThanI64','gt'],
  ['GreaterThanOrEqualI64','ge'],['XorBool','xor_bool']
]);
// Caller supplies independently computed exact source identity. This API
// consumes an already parsed JSON document; it does not authenticate raw
// receipt bytes or replace a strict receipt parser.
export function projectScalarCfgViaSsa(doc,expectedUnit,expectedDigest){
  const primary=verifyScalarCfg(doc);
  need(doc.unit===expectedUnit&&doc.source_sha256===expectedDigest,'CFG source mismatch');
  const sig=new Map(doc.functions.map(f=>[f.name,f.name+'/'+f.params.length]));
  const functions=doc.functions.map(f=>{
    const ordered=[f.blocks.find(b=>b.id===f.entry),...f.blocks.filter(b=>b.id!==f.entry)];
    const indexes=new Map(ordered.map((b,i)=>[b.id,i]));
    const incoming=ordered.map(()=>new Map());
    const target=e=>{const n=indexes.get(e.target);need(n!==undefined&&n!==0,'unsupported entry edge');return n;};
    const edge=(from,e)=>{const n=target(e);need(!incoming[n].has(from),'unsupported parallel edge');incoming[n].set(from,e.args);};
    for(let n=0;n<ordered.length;n++){
      const t=ordered[n].term;
      if(t.op==='jump')edge(n,t.edge);
      if(t.op==='branch'){edge(n,t.yes);edge(n,t.no);}
    }
    const alias=new Map(),slots=new Set();
    for(let n=0;n<ordered.length;n++)for(const o of ordered[n].ops)if(o.op==='Argument'){
      const k=Number(BigInt(o.integer));need(n===0&&!slots.has(k),'nonunique entry argument');
      slots.add(k);alias.set(o.id,'p'+k);
    }
    need(slots.size===f.params.length,'incomplete argument inventory');
    const ref=id=>alias.get(id)??'v'+id;
    const blocks=ordered.map((b,n)=>{
      const phis=b.params.map((p,k)=>({id:ref(p.id),type:p.type,
        inputs:[...incoming[n]].sort((a,b)=>a[0]-b[0]).map(([from,args])=>({from,id:ref(args[k])}))}));
      const ops=b.ops.filter(o=>o.op!=='Argument').map(o=>{
        const head={id:ref(o.id),type:o.type};
        if(o.op==='ConstantI64')return {...head,op:'const',value:BigInt(o.integer).toString()};
        if(o.op==='ConstantBool')return {...head,op:'const',value:o.boolean};
        if(o.op==='Call')return {...head,op:'call',callee:sig.get(o.target),args:o.args.map(ref)};
        if(o.op==='BoolNot')return {...head,op:'not',args:[ref(o.left)]};
        need(binary.has(o.op),'opcode outside secondary verifier profile');
        return {...head,op:binary.get(o.op),args:[ref(o.left),ref(o.right)]};
      });
      const t=b.term;
      const term=t.op==='return'?{op:'return',value:ref(t.value)}:
        t.op==='jump'?{op:'jump',to:target(t.edge)}:
        {op:'branch',cond:ref(t.condition),yes:target(t.yes),no:target(t.no)};
      return {phis,ops,term};
    });
    return {id:sig.get(f.name),params:f.params.map((type,k)=>({id:'p'+k,type})),result:f.ret,blocks};
  });
  const projected={schema:'atto-ssa-evidence-v1',unit:doc.unit,source_sha256:doc.source_sha256,
    compiler:doc.producer,compiler_version:'canonical-cfg-bridge-v1',functions};
  const secondary=verifySsaEvidence(JSON.stringify(projected),expectedUnit,expectedDigest);
  // Every input value is represented once, including entry argument loads.
  // Each phi edge argument is an explicit use in both representations.
  need(primary.functions===secondary.functions&&primary.blocks===secondary.blocks&&
    primary.definitions===secondary.defs&&primary.uses===secondary.uses,'projection inventory mismatch');
  return {projected,report:{schema:'atto-scalar-cfg-secondary-verification-v1',primary,secondary,
    source_lowering_verified:false,semantic_equivalence_proved:false,merge_eligible:false,g8_certified:false}};
}
export function verifyScalarCfgViaSsa(doc,expectedUnit,expectedDigest){
  return projectScalarCfgViaSsa(doc,expectedUnit,expectedDigest).report;
}

// Reference proof-candidate extraction for the independently checked normal-flow
// scalar CFG. Not source-lowering authentication, exceptional-flow proof,
// compiler admission or permission to erase a runtime check.
const I64_MIN=-(1n<<63n), I64_MAX=(1n<<63n)-1n;
const comparison=new Map([
 ['LessThanI64','lt'],['LessThanOrEqualI64','le'],
 ['GreaterThanI64','gt'],['GreaterThanOrEqualI64','ge'],
 ['EqualI64','eq'],['NotEqualI64','ne']
]);
const inverse={lt:'ge',le:'gt',gt:'le',ge:'lt',eq:'ne',ne:'eq'};
const swapped={lt:'gt',le:'ge',gt:'lt',ge:'le',eq:'eq',ne:'ne'};
const min=(a,b)=>a<b?a:b, max=(a,b)=>a>b?a:b;
const full=()=>[I64_MIN,I64_MAX];
const contains=([lo,hi],x)=>lo<=x&&x<=hi;
function refine(facts,id,op,k){
 const [lo,hi]=facts.get(id)??full();
 let a=lo,b=hi;
 switch(op){
  case 'lt': b=min(hi,k-1n);break;
  case 'le': b=min(hi,k);break;
  case 'gt': a=max(lo,k+1n);break;
  case 'ge': a=max(lo,k);break;
  case 'eq': a=max(lo,k);b=min(hi,k);break;
  case 'ne': if(lo===k)a=lo+1n;else if(hi===k)b=hi-1n;break;
 }
 if(a>b)return false;
 facts.set(id,[a,b]);return true;
}
export function deriveScalarDivisionCandidates(doc,expectedUnit,expectedDigest){
 // Additional candidate-analysis budget, before expensive structural checking.
 need(Array.isArray(doc?.functions)&&doc.functions.length<=65,'candidate function budget');
 let total=0;
 for(const f of doc.functions){
  need(Array.isArray(f?.blocks)&&f.blocks.length<=128,'candidate block budget');
  for(const b of f.blocks){
   need(Array.isArray(b?.ops)&&Array.isArray(b?.params),'candidate operation shape');
   total+=b.ops.length+b.params.length;
   need(total<=16384,'candidate definition budget');
  }
 }
 const verification=verifyScalarCfgViaSsa(doc,expectedUnit,expectedDigest);
 const candidates=[];
 for(const f of doc.functions){
  const defs=new Map(f.blocks.flatMap(b=>b.ops.map(o=>[o.id,o])));
  const byId=new Map(f.blocks.map(b=>[b.id,b]));
  const incoming=new Map(f.blocks.map(b=>[b.id,0]));
  const edges=t=>t.op==='return'?[]:t.op==='jump'?[t.edge]:[t.yes,t.no];
  for(const b of f.blocks)for(const e of edges(b.term))incoming.set(e.target,incoming.get(e.target)+1);
  // A reachable graph with one predecessor per non-entry block and no
  // incoming entry edge is a tree. Joins, phi, loops and opaque calls are
  // intentionally outside this pilot, even if structural validation passed.
  const supported=f.blocks.every(b=>b.params.length===0&&
    incoming.get(b.id)===(b.id===f.entry?0:1)&&!b.ops.some(o=>o.op==='Call'));
  const emit=(b,o,verdict,guards)=>candidates.push({
   function_id:f.name+'/'+f.params.length,block_id:b.id,operation_id:o.id,
   opcode:o.op,operand_ids:[o.left,o.right],model_result:verdict,guards,
   runtime_check:'retain'
  });
  if(!supported){
   for(const b of f.blocks)for(const o of b.ops)if(o.op==='CheckedDivide')emit(b,o,'unsupported',[]);
   continue;
  }
  const todo=[{id:f.entry,facts:new Map(),guards:[],feasible:true}];
  for(let cursor=0;cursor<todo.length;cursor++){
   const {id,facts,guards,feasible}=todo[cursor],b=byId.get(id);
   for(const o of b.ops){
    if(o.op==='CheckedDivide'){
     let verdict='unknown';
     if(feasible){
      const lhs=facts.get(o.left)??full(),rhs=facts.get(o.right)??full();
      if(!contains(rhs,0n)&&!(contains(lhs,I64_MIN)&&contains(rhs,-1n)))verdict='model_safe';
     }else verdict='contradictory_path';
     emit(b,o,verdict,guards.slice());
    }
    if(o.type==='int')facts.set(o.id,o.op==='ConstantI64'?[BigInt(o.integer),BigInt(o.integer)]:full());
   }
   const t=b.term;
   for(const [index,e] of edges(t).entries()){
    const next=new Map(facts),nextGuards=guards.slice();
    let possible=feasible;
    if(t.op==='branch'&&possible){
     const cond=defs.get(t.condition),op=comparison.get(cond?.op);
     if(op){
      const lhs=defs.get(cond.left),rhs=defs.get(cond.right);
      let id,k,relation=index===0?op:inverse[op];
      if(rhs?.op==='ConstantI64'){id=cond.left;k=BigInt(rhs.integer);}
      else if(lhs?.op==='ConstantI64'){id=cond.right;k=BigInt(lhs.integer);relation=swapped[relation];}
      if(id!==undefined){
       possible=refine(next,id,relation,k);
       nextGuards.push({block_id:b.id,condition_id:t.condition,target_id:e.target,taken:index===0,operand_id:id,constant:k.toString(),comparison:relation});
      }
     }
    }
    todo.push({id:e.target,facts:next,guards:nextGuards,feasible:possible});
   }
  }
 }
 return {schema:'atto-scalar-division-candidates-v1',unit:doc.unit,source_sha256:doc.source_sha256,
  producer:doc.producer,verification,candidates,source_lowering_verified:false,
  exceptional_flow_verified:false,check_elision_authorized:false};
}
