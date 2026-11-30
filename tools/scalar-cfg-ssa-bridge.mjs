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
