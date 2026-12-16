// Restricted normal-flow caller model. Conditional proof evidence only.
import {admitAffineLoop} from './gradual_affine_loop_admission.mjs';
export function buildAffineCallerSmt(doc,caller='main',callee='accumulate'){
 const admission=admitAffineLoop(doc,callee);
 const need=(ok,m)=>{if(!ok)throw Error('affine caller: '+m)};
 const f=doc.functions.find(f=>f.name===caller);
 need(f&&caller!==callee&&f.ret==='int'&&f.params.every(t=>t==='int')&&[1,3].includes(f.blocks.length),'caller shape');
 const entry=f.blocks.find(b=>b.id===f.entry);
 let b=entry,guard=null,taken=null;
 if(f.blocks.length===3){
  const t=entry.term;
  need(t.op==='branch'&&t.yes.target!==t.no.target&&!entry.params.length,'branch shape');
  const yes=f.blocks.find(x=>x.id===t.yes.target),no=f.blocks.find(x=>x.id===t.no.target);
  need(yes&&no&&yes!==entry&&no!==entry&&[yes,no].every(x=>!x.params.length&&x.term.op==='return'),'return arms');
  const arms=[yes,no].filter(x=>x.ops.at(-1)?.op==='Call'&&x.ops.at(-1).target===callee);
  need(arms.length===1,'unique direct call arm');
  b=arms[0];taken=b===yes;
  need(!(taken?no:yes).ops.some(o=>o.op==='Call'),'opaque alternative arm');
  guard=entry.ops.at(-1);
  need(guard?.id===t.condition&&['LessThanI64','LessThanOrEqualI64','GreaterThanI64','GreaterThanOrEqualI64','EqualI64','NotEqualI64'].includes(guard.op),'guard comparison');
 }
 const call=b.ops.at(-1);
 need(!b.params.length&&call?.op==='Call'&&call.target===callee&&call.args.length===2&&b.term.op==='return'&&b.term.value===call.id,'direct returned call');
 const lines=['(set-option :timeout 5000)','(set-logic QF_NIA)','(define-fun valid ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))'];
 const defs=new Map(),args=f.params.map((_,i)=>{const x='a'+i;lines.push('(declare-const '+x+' Int)','(assert (valid '+x+'))');return x;});
 const read=id=>{need(defs.has(id),'missing value');return defs.get(id);};
 function evaluate(o){
  need(o.type==='int','integer caller values only');
  let v;
  if(o.op==='Argument')v=args[Number(o.integer)];
  else if(o.op==='ConstantI64'){const n=BigInt(o.integer);v=n<0n?'(- '+(-n)+')':String(n);}
  else {
   const op={CheckedAdd:'+',CheckedSubtract:'-',CheckedMultiply:'*'}[o.op];
   need(typeof op==='string','unsupported operation');
   v='v'+o.id;
   lines.push('(declare-const '+v+' Int)','(assert (= '+v+' ('+op+' '+read(o.left)+' '+read(o.right)+')))','(assert (valid '+v+'))');
  }
  need(v!==undefined,'missing argument');defs.set(o.id,v);
 }
 if(guard){
  entry.ops.slice(0,-1).forEach(evaluate);
  const op={LessThanI64:'<',LessThanOrEqualI64:'<=',GreaterThanI64:'>',GreaterThanOrEqualI64:'>=',EqualI64:'=',NotEqualI64:'distinct'}[guard.op];
  const g='('+op+' '+read(guard.left)+' '+read(guard.right)+')';
  lines.push('(assert '+(taken?g:'(not '+g+')')+')');
 }
 b.ops.slice(0,-1).forEach(evaluate);
 const n=read(call.args[0]),a=read(call.args[1]);
 lines.push('(echo "reachable")','(check-sat)','(echo "negative_bound")','(push)','(assert (< '+n+' 0))','(check-sat)','(pop)',
  '(echo "sum_out_of_range")','(push)','(assert (not (valid (+ '+a+' '+n+'))))','(check-sat)','(pop)');
 return {schema:'atto-gradual-affine-caller-smt-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,caller,callee,call:call.id,
  arguments:[...call.args],branch:guard?{condition:guard.id,taken}:null,admission,script:lines.join('\n')+'\n',evidence:'model_only',check_elision:false};
}
export function classifyAffineCallerSmt(model,out){
 if(typeof out!=='string'||!/^reachable\n(?:sat|unsat|unknown)\nnegative_bound\n(?:sat|unsat|unknown)\nsum_out_of_range\n(?:sat|unsat|unknown)\n$/.test(out))throw Error('affine caller: invalid transcript');
 const [,reach,,negative,,sum]=out.split('\n');
 if(reach==='unsat'&&[negative,sum].includes('sat'))throw Error('affine caller: inconsistent transcript');
 const status=[reach,negative,sum].includes('unknown')?'UNKNOWN':reach==='unsat'?'UNREACHABLE_NORMAL_CALL':negative==='unsat'&&sum==='unsat'?'MODEL_PRECONDITIONS_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE';
 return {status,caller:model.caller,callee:model.callee,call:model.call,reachability:reach,negative_bound:negative,sum_out_of_range:sum,evidence:'model_only',check_elision:false};
}
