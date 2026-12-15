// Host-side experimental verifier of supplied checked SSA, not compiler attestation.
// No guest execution, runtime dependencies or source reconstruction.
const SCHEMA = 'atto-ssa-evidence-v1';
const MAX_TEXT = 1048576;
const fail = message => { throw new Error(message); };
const requireOK = (ok, message) => { if (!ok) fail(message); };
const object = (v, keys) => {
  requireOK(v !== null && typeof v === 'object' && !Array.isArray(v)
    && Object.keys(v).length === keys.length && keys.every(k => Object.hasOwn(v,k)), 'unexpected record shape');
};
const array = (v,max) => {
  requireOK(Array.isArray(v) && v.length <= max, 'invalid or oversized inventory');
  return v;
};
const name = v => typeof v === 'string' && /^[A-Za-z_][A-Za-z0-9_]{0,127}(?![\s\S])/u.test(v);
const type = v => v === 'int' || v === 'bool';
const digest = v => typeof v === 'string' && /^[0-9a-f]{64}(?![\s\S])/u.test(v);
const label = v => typeof v === 'string' && v.length > 0 && v.length <= 128 && !/[\u0000-\u0020\u007f-\u009f\uD800-\uDFFF]/u.test(v);
function unitPath(v) {
  return typeof v === 'string' && v.length <= 1024 && v.endsWith('.atto') &&
    !/[:\\\u0000-\u001f\u007f-\u009f\uD800-\uDFFF]/u.test(v) &&
    v.split('/').every(p=>p && p!=='.' && p!=='..') &&
    [...v].reduce((n,c)=>{const x=c.codePointAt(0);return n+(x<128?1:x<2048?2:x<65536?3:4);},0)<=1024;
}
function successors(term,n) {
  const target = x => Number.isInteger(x) && x > 0 && x < n;
  requireOK(term && typeof term === 'object','missing terminator');
  if(term.op==='jump'){
    object(term,['op','to']);requireOK(target(term.to),'invalid jump target');return [term.to];
  }
  if(term.op==='branch'){
    object(term,['op','cond','yes','no']);
    requireOK(target(term.yes)&&target(term.no)&&term.yes!==term.no,'invalid branch targets');
    return [term.yes,term.no];
  }
  object(term,['op','value']);requireOK(term.op==='return','unsupported terminator');return [];
}
function dominators(succ) {
  const n=succ.length, pred=Array.from({length:n},()=>[]);
  succ.forEach((ss,b)=>ss.forEach(s=>pred[s].push(b)));
  const seen=new Set([0]), work=[0];
  while(work.length)for(const s of succ[work.pop()])if(!seen.has(s)){seen.add(s);work.push(s);}
  requireOK(seen.size===n,'unreachable block');
  const bit=i=>1n<<BigInt(i), all=(1n<<BigInt(n))-1n;
  const dom=Array(n).fill(all);dom[0]=1n;
  // Each changing pass removes at least one bit; total is bounded by n*n.
  for(let pass=0;pass<=n*n;pass++){
    let changed=false;
    for(let b=1;b<n;b++){
      let d=all;for(const p of pred[b])d&=dom[p];d|=bit(b);
      if(d!==dom[b]){dom[b]=d;changed=true;}
    }
    if(!changed)return {pred,dominates:(a,b)=>(dom[b]&bit(a))!==0n};
  }
  fail('dominance did not converge');
}
function verifyFunction(fn, signatures, budget) {
  const blocks=array(fn.blocks,128);
  requireOK(blocks.length>0 && (budget.blocks+=blocks.length)<=128,'block budget');
  for(const b of blocks){
    object(b,['phis','ops','term']);array(b.phis,4096);array(b.ops,4096);
  }
  const succ=blocks.map(b=>successors(b.term,blocks.length));
  const {pred,dominates}=dominators(succ);
  const defs=new Map();
  const define=(id,t,b,p)=>{
    requireOK(name(id)&&type(t)&&!defs.has(id)&&++budget.defs<=4096,'invalid definition inventory');
    defs.set(id,{type:t,block:b,pos:p});
  };
  for(const p of fn.params)define(p.id,p.type,-1,-1);
  for(let b=0;b<blocks.length;b++){
    for(const p of blocks[b].phis){
      object(p,['id','type','inputs']);array(p.inputs,128);define(p.id,p.type,b,-1);
    }
    for(let i=0;i<blocks[b].ops.length;i++){
      const op=blocks[b].ops[i];
      requireOK(op!==null&&typeof op==='object','invalid operation');
      const extra=op.op==='const'?['value']:op.op==='call'?['callee','args']:['args'];
      object(op,['id','type','op',...extra]);define(op.id,op.type,b,i);
    }
  }
  const use=(id,b,pos)=>{
    requireOK(++budget.uses<=16384&&name(id),'operand budget or identity');
    const d=defs.get(id);
    requireOK(d&&(d.block===-1||(d.block===b?d.pos<pos:dominates(d.block,b))),'definition does not dominate use');
    return d.type;
  };
  for(let b=0;b<blocks.length;b++){
    const block=blocks[b];
    for(const p of block.phis){
      requireOK(b!==0&&p.inputs.length===pred[b].length,'incomplete phi predecessor inventory');
      const seen=new Set();
      for(const input of p.inputs){
        object(input,['from','id']);
        requireOK(pred[b].includes(input.from)&&!seen.has(input.from),'invalid phi predecessor');
        seen.add(input.from);
        requireOK(use(input.id,input.from,blocks[input.from].ops.length)===p.type,'phi operand type');
      }
    }
    for(let i=0;i<block.ops.length;i++){
      const op=block.ops[i];
      if(op.op==='const'){
        if(op.type==='bool')requireOK(typeof op.value==='boolean','invalid boolean constant');
        else{
          requireOK(typeof op.value==='string'&&op.value.length<=20&&/^(?:0|-?[1-9][0-9]*)(?![\s\S])/u.test(op.value),'invalid integer constant');
          const x=BigInt(op.value);requireOK(x>=-(1n<<63n)&&x<(1n<<63n),'integer constant range');
        }
        continue;
      }
      const args=array(op.args,1024).map(id=>use(id,b,i));
      if(op.op==='call'){
        const callee=signatures.get(op.callee);
        requireOK(callee&&callee.result===op.type&&callee.params.length===args.length&&args.every((t,j)=>t===callee.params[j].type),'call signature mismatch');
        budget.calls++;
      }else if(op.op==='copy'){
        requireOK(args.length===1&&args[0]===op.type,'copy type mismatch');
      }else if(['add','sub','mul','checked_add','checked_sub','checked_mul','checked_div'].includes(op.op)){
        requireOK(op.type==='int'&&args.length===2&&args.every(t=>t==='int'),'arithmetic type mismatch');
      }else if(['eq','ne'].includes(op.op)){
        requireOK(op.type==='bool'&&args.length===2&&args[0]===args[1],'equality type mismatch');
      }else if(['lt','le','gt','ge'].includes(op.op)){
        requireOK(op.type==='bool'&&args.length===2&&args.every(t=>t==='int'),'comparison type mismatch');
      }else if(op.op==='xor_bool'){
        requireOK(op.type==='bool'&&args.length===2&&args.every(t=>t==='bool'),'boolean xor type mismatch');
      }else if(op.op==='not'){
        requireOK(op.type==='bool'&&args.length===1&&args[0]==='bool','not type mismatch');
      }else fail('unsupported operation');
    }
    const t=block.term;
    if(t.op==='branch')requireOK(use(t.cond,b,block.ops.length)==='bool','branch condition type');
    if(t.op==='return')requireOK(use(t.value,b,block.ops.length)===fn.result,'return type');
  }
}
// Input is JSON.stringify-compatible compact JSON, with optional final LF.
// Exact round trip rejects duplicate keys, alternative number spellings,
// extraneous whitespace and ambiguous representations without a second parser.
// Caller supplies independently computed source digest and logical unit.
export function verifySsaEvidence(text,expectedUnit,expectedSourceSha256) {
  requireOK(typeof text==='string'&&text.length<=MAX_TEXT,'evidence text budget');
  requireOK(unitPath(expectedUnit)&&digest(expectedSourceSha256),'invalid expected source identity');
  const raw=text.endsWith('\n')?text.slice(0,-1):text;
  const doc=JSON.parse(raw);
  requireOK(JSON.stringify(doc)===raw,'noncanonical JSON representation');
  object(doc,['schema','unit','source_sha256','compiler','compiler_version','functions']);
  requireOK(doc.schema===SCHEMA&&doc.unit===expectedUnit&&doc.source_sha256===expectedSourceSha256,'source or schema mismatch');
  requireOK(typeof doc.compiler==='string'&&/^atto-source\.[a-z0-9-]{1,64}(?![\s\S])/u.test(doc.compiler)&&label(doc.compiler_version),'invalid producer label');
  const functions=array(doc.functions,128),signatures=new Map();
  requireOK(functions.length>0,'empty function inventory');
  for(const fn of functions){
    object(fn,['id','params','result','blocks']);
    requireOK(typeof fn.id==='string'&&fn.id.length<=133&&!signatures.has(fn.id)&&type(fn.result),'invalid function identity');
    array(fn.params,1024);
    const slash=fn.id.lastIndexOf('/');
    requireOK(name(fn.id.slice(0,slash))&&fn.id.slice(slash+1)===String(fn.params.length),'function arity identity');
    for(const p of fn.params){object(p,['id','type']);requireOK(name(p.id)&&type(p.type),'invalid parameter');}
    signatures.set(fn.id,fn);
  }
  const budget={blocks:0,defs:0,uses:0,calls:0};
  for(const fn of functions)verifyFunction(fn,signatures,budget);
  return {schema:SCHEMA,structural_valid:true,functions:functions.length,...budget,
    source_identity_matched:true,producer_attested:false,semantic_equivalence_proved:false,g8_certified:false};
}


// Compare verified structure modulo function-list order and local SSA names.
// Block numbering, operation order, argument order, terminator targets and
// types remain significant. This is not equivalence of optimized programs.
function normalizedFunctions(doc) {
  return [...doc.functions].sort((a,b)=>a.id<b.id?-1:a.id>b.id?1:0).map(fn=>{
    const ids=new Map();
    const define=v=>{ids.set(v.id,'d'+ids.size);};
    fn.params.forEach(define);
    for(const b of fn.blocks){b.phis.forEach(define);b.ops.forEach(define);}
    const ref=id=>ids.get(id);
    return {id:fn.id,result:fn.result,params:fn.params.map(p=>p.type),blocks:fn.blocks.map(b=>({
      phis:b.phis.map(p=>({id:ref(p.id),type:p.type,inputs:[...p.inputs].sort((a,b)=>a.from-b.from).map(i=>[i.from,ref(i.id)])})),
      ops:b.ops.map(o=>({id:ref(o.id),type:o.type,op:o.op,
        ...(o.op==='const'?{value:o.value}:o.op==='call'?{callee:o.callee,args:o.args.map(ref)}:{args:o.args.map(ref)})})),
      term:b.term.op==='return'?{op:'return',value:ref(b.term.value)}:
        b.term.op==='jump'?{op:'jump',to:b.term.to}:
        {op:'branch',cond:ref(b.term.cond),yes:b.term.yes,no:b.term.no}
    }))};
  });
}
export function compareSsaEvidence(left,right,expectedUnit,expectedSourceSha256) {
  const a=verifySsaEvidence(left,expectedUnit,expectedSourceSha256);
  const b=verifySsaEvidence(right,expectedUnit,expectedSourceSha256);
  const l=JSON.parse(left),r=JSON.parse(right);
  const x=new Map(normalizedFunctions(l).map(f=>[f.id,JSON.stringify(f)]));
  const y=new Map(normalizedFunctions(r).map(f=>[f.id,JSON.stringify(f)]));
  const differences=[...new Set([...x.keys(),...y.keys()])].sort().filter(k=>x.get(k)!==y.get(k));
  const distinct=l.compiler!==r.compiler;
  return {schema:'atto-ssa-structural-comparison-v1',equal:differences.length===0,
    distinct_declared_producers:distinct,structural_candidate:distinct&&differences.length===0,
    differing_functions:differences,left:a,right:b,producer_attested:false,
    semantic_equivalence_proved:false,g8_certified:false};
}
