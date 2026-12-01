// Report-only, acyclic path expansion of independently verified scalar SSA.
// Every predecessor edge supplies its own simultaneous block parameters.
// Never infer a loop invariant or authorize removal of a check.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
export function buildPathSmt(doc,selected='main'){
  if(!doc||!Array.isArray(doc.functions)||doc.functions.length>65)throw Error('path function budget');
  let blocks=0,defs=0;
  for(const f of doc.functions){
    if(!f||!Array.isArray(f.blocks)||(blocks+=f.blocks.length)>128)throw Error('path block budget');
    for(const b of f.blocks){
      if(!b||!Array.isArray(b.ops)||!Array.isArray(b.params)||
         (defs+=b.ops.length+b.params.length)>4096)throw Error('path definition budget');
    }
  }
  const inv=verifyScalarCfg(doc);
  if(inv.uses>16384)throw Error('path use budget');
  const f=doc.functions.find(f=>f.name===selected);
  if(!f)throw Error('path selector');
  const map=new Map(f.blocks.map(b=>[b.id,b]));
  const lines=['(set-option :timeout 5000)','(set-logic QF_NIA)',
    '(define-fun valid ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))'];
  const queries=[]; let serial=0,fuel=0,visits=0,returns=0;
  const emit=x=>lines.push(x);
  const query=(kind,site,scope,predicate)=>{
    if(queries.length>=256)throw Error('path query budget');
    const label='q'+queries.length;queries.push({label,kind,site,scope:[...scope]});
    emit('(echo "'+label+'")');emit('(push)');
    if(predicate)emit('(assert '+predicate+')');
    emit('(check-sat)');emit('(pop)');
  };
  const bind=(type,expr)=>{
    const v='v'+serial++;
    emit('(declare-const '+v+' '+(type==='int'?'Int':'Bool')+')');
    if(expr!==undefined)emit('(assert (= '+v+' '+expr+'))');
    return v;
  };
  const bound=v=>emit('(assert (valid '+v+'))');
  const args=f.params.map(t=>{const v=bind(t);if(t==='int')bound(v);return v});
  const bin={CheckedAdd:'+',CheckedSubtract:'-',CheckedMultiply:'*',
    LessThanI64:'<',LessThanOrEqualI64:'<=',GreaterThanI64:'>',GreaterThanOrEqualI64:'>=',
    EqualI64:'=',NotEqualI64:'distinct',EqualBool:'=',NotEqualBool:'distinct',XorBool:'xor'};
  function walk(id,incoming,values,ancestors,route,parentScope){
    if(ancestors.includes(id))throw Error('cycle requires invariant');
    if(++visits>128)throw Error('path expansion budget');
    const b=map.get(id),env=new Map(values),stack=[...ancestors,id],scope=[...parentScope,visits];
    b.params.forEach((p,i)=>env.set(p.id,incoming[i]));
    const read=id=>{if(!env.has(id))throw Error('missing path operand');return env.get(id)};
    for(const o of b.ops){
      if(++fuel>4096)throw Error('path instruction budget');
      let v;
      if(o.op==='Argument')v=args[Number(o.integer)];
      else if(o.op==='ConstantI64'){const n=BigInt(o.integer);v=n<0n?'(- '+(-n)+')':String(n);}
      else if(o.op==='ConstantBool')v=String(o.boolean);
      else if(o.op==='BoolNot')v=bind('bool','(not '+read(o.left)+')');
      else if(Object.hasOwn(bin,o.op)){
        v=bind(o.type,'('+bin[o.op]+' '+read(o.left)+' '+read(o.right)+')');
        if(o.op.startsWith('Checked')){
          const site=route+'/'+id+':'+o.id+':'+o.op;
          query('reachable',site,scope);query('overflow',site,scope,'(not (valid '+v+'))');bound(v);
        }
      }else throw Error('unsupported path opcode');
      env.set(o.id,v);
    }
    const t=b.term;
    if(t.op==='return'){++returns;query('normal_return',route+'/'+id,scope);return}
    const edge=(e,suffix,condition)=>{
      const actual=e.args.map(read);
      emit('(push)');if(condition)emit('(assert '+condition+')');
      walk(e.target,actual,env,stack,route+'/'+id+suffix,scope);
      emit('(pop)');
    };
    if(t.op==='jump')edge(t.edge,':jump');
    else {const c=read(t.condition);edge(t.yes,':true',c);edge(t.no,':false','(not '+c+')')}
  }
  walk(f.entry,[],new Map(),[],selected,[]);
  return {schema:'atto-gradual-path-smt-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,
    selected,queries,script:lines.join('\n')+'\n',returns,evidence:'model_only',check_elision:false};
}
export function classifyPathSmt(model,out){
  if(typeof out!=='string'||out.length>65536)throw Error('path transcript budget');
  const lines=out.split('\n');
  if(lines.pop()!==''||lines.length!==2*model.queries.length)throw Error('path transcript inventory');
  const rows=model.queries.map((q,i)=>{
    const status=lines[2*i+1];
    if(lines[2*i]!==q.label||!['sat','unsat','unknown'].includes(status))throw Error('path transcript order/status');
    return {...q,status};
  });
  // Every child scope adds constraints. A proven unreachable prefix cannot
  // regain reachability; sibling visits, even at the same join block, are distinct.
  const unreachable=new Set();
  for(const row of rows){
    if(!Array.isArray(row.scope)||!row.scope.length||row.scope.some(n=>!Number.isSafeInteger(n)||n<1||n>128))throw Error('path scope inventory');
    if(row.status==='sat'&&row.scope.some(n=>unreachable.has(n)))throw Error('inconsistent path transcript');
    if(row.kind==='reachable'&&row.status==='unsat')unreachable.add(row.scope.at(-1));
  }
  const obligations=[],normalReturns=[];
  for(let i=0;i<rows.length;i++){
    const a=rows[i];
    if(a.kind==='normal_return'){normalReturns.push(a);continue}
    const b=rows[++i];
    if(a.kind!=='reachable'||!b||b.kind!=='overflow'||a.site!==b.site)throw Error('path query pair');
    if(a.status==='unsat'&&b.status==='sat')throw Error('inconsistent path transcript');
    const result=a.status==='sat'?(b.status==='unsat'?'model_safe':b.status==='sat'?'model_counterexample_possible':'unknown'):
      a.status==='unsat'?'unreachable_normal_path':'unknown';
    obligations.push({site:a.site,result,reachability:a.status,overflow:b.status,disposition:'no_change_requested'});
  }
  if(normalReturns.length!==model.returns)throw Error('path return inventory');
  return {evidence:'model_only',obligations,normalReturns,check_elision:false};
}
