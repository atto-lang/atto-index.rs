// Bounded call expansion of verified scalar SSA. Model only, never check elision.
// Each invocation has fresh SSA bindings. The next normal continuation exists
// only if the preceding checked arithmetic succeeded. No branch, loop or
// recursion summary is inferred. Solver text is generated, not source text.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
export function buildCallSmt(doc, selected='main') {
  // Preflight before the independent dominance checker; do not pass an
  // oversized externally supplied document into its graph construction.
  if(!doc||!Array.isArray(doc.functions)||doc.functions.length>65)throw Error('call model function budget');
  let blocks=0,defs=0;
  for(const f of doc.functions){
    if(!f||!Array.isArray(f.blocks)||(blocks+=f.blocks.length)>128)throw Error('call model block budget');
    for(const b of f.blocks){
      if(!b||!Array.isArray(b.ops)||!Array.isArray(b.params)||
         (defs+=b.ops.length+b.params.length)>4096)throw Error('call model definition budget');
    }
  }
  const inventory=verifyScalarCfg(doc);
  if(inventory.blocks>128||inventory.definitions>4096||inventory.uses>16384)
    throw Error('call model document budget');
  const funcs=new Map(doc.functions.map(f=>[f.name,f]));
  const root=funcs.get(selected);
  if(!root)throw Error('call model selector');
  const lines=['(set-option :timeout 5000)','(set-logic QF_NIA)',
    '(define-fun valid ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))'];
  const queries=[]; let next=0, fuel=0, calls=0;
  const fresh=()=> 'v'+next++;
  const emit=s=>lines.push(s);
  const query=(kind,context,assertion)=>{
    if(queries.length>=256)throw Error('call model query budget');
    const label='q'+queries.length;
    queries.push({label,kind,context});
    emit('(echo "'+label+'")');emit('(push)');
    if(assertion)emit('(assert '+assertion+')');
    emit('(check-sat)');emit('(pop)');
  };
  const bound=value=>{emit('(assert (valid '+value+'))');};
  const evalFn=(f,args,stack,context)=>{
    if(stack.includes(f.name)||stack.length>=16||++calls>128)throw Error('recursive or excessive calls');
    if(f.ret!=='int'||f.params.some(t=>t!=='int')||f.blocks.length!==1||
       f.blocks[0].params.length||f.blocks[0].term.op!=='return')throw Error('unsupported call model control/type');
    const b=f.blocks[0], defs=new Map();
    for(const o of b.ops){
      if(++fuel>4096)throw Error('call model expansion budget');
      const use=id=>{if(!defs.has(id))throw Error('missing expanded operand');return defs.get(id)};
      if(o.type!=='int')throw Error('unsupported call model type');
      let v;
      if(o.op==='Argument')v=args[Number(o.integer)];
      else if(o.op==='ConstantI64'){
        const n=BigInt(o.integer);v=n<0n?'(- '+(-n)+')':String(n);
      }else if(o.op==='Call'){
        v=evalFn(funcs.get(o.target),o.args.map(use),[...stack,f.name],context+'/'+o.id+':'+o.target);
      }else{
        const op={CheckedAdd:'+',CheckedSubtract:'-',CheckedMultiply:'*'}[o.op];
        if(!op)throw Error('unsupported call model opcode');
        v=fresh();
        emit('(declare-const '+v+' Int)');
        emit('(assert (= '+v+' ('+op+' '+use(o.left)+' '+use(o.right)+')))');
        const site=context+'/'+o.id+':'+o.op;
        query('reachable',site,null);
        query('overflow',site,'(not (valid '+v+'))');
        bound(v); // only normal continuation, not permission to omit the check
      }
      if(v===undefined)throw Error('missing call argument');
      defs.set(o.id,v);
    }
    if(!defs.has(b.term.value))throw Error('missing return value');
    return defs.get(b.term.value);
  };
  const args=root.params.map(t=>{
    if(t!=='int')throw Error('unsupported call model argument');
    const v=fresh();emit('(declare-const '+v+' Int)');bound(v);return v;
  });
  const result=evalFn(root,args,[],selected);
  query('normal_return',selected,null);
  return {schema:'atto-gradual-call-smt-v1',evidence:'model_only',selected,
    source_sha256:doc.source_sha256,producer:doc.producer,unit:doc.unit,
    calls,queries,script:lines.join('\n')+'\n',result,check_elision:false};
}
export function classifyCallSmt(model,output){
  if(typeof output!=='string'||output.length>65536)throw Error('solver transcript budget');
  const lines=output.split('\n');
  if(lines.pop()!==''||lines.length!==model.queries.length*2)throw Error('solver transcript inventory');
  const rows=model.queries.map((q,i)=>{
    if(lines[2*i]!==q.label||!['sat','unsat','unknown'].includes(lines[2*i+1]))
      throw Error('solver transcript order or status');
    return {...q,status:lines[2*i+1]};
  });
  if(rows.length<1||rows.length%2!==1||rows.at(-1).kind!=='normal_return')throw Error('query inventory');
  const obligations=[];
  let infeasible=false;
  for(let i=0;i<rows.length-1;i+=2){
    const a=rows[i],b=rows[i+1];
    if(a.kind!=='reachable'||b.kind!=='overflow'||a.context!==b.context)throw Error('query pairing');
    // The overflow query adds a constraint to the reachability query.
    // Normal continuation only adds constraints in this straight-line model.
    if((a.status==='unsat'&&b.status==='sat')||
       (infeasible&&(a.status==='sat'||b.status==='sat')))
      throw Error('inconsistent call transcript');
    if(a.status==='unsat')infeasible=true;
    const result=a.status==='sat'?(b.status==='unsat'?'model_safe':b.status==='sat'?'model_counterexample_possible':'unknown'):
      a.status==='unsat'?'unreachable_normal_path':'unknown';
    obligations.push({context:a.context,result,reachability:a.status,overflow:b.status,disposition:'no_change_requested'});
  }
  if(infeasible&&rows.at(-1).status==='sat')throw Error('inconsistent call transcript');
  return {evidence:'model_only',obligations,normal_return:rows.at(-1).status,check_elision:false};
}
