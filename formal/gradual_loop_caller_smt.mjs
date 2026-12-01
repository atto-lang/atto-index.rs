// Model-only proof candidate for one direct call into an admitted symbolic loop.
// Caller is straight-line or a single integer comparison with two return arms.
// Analyze only the uniquely selected direct call on its normal incoming path.
import {admitSymbolicUnitLoop} from './gradual_unit_loop_smt.mjs';
export function buildLoopCallerSmt(doc,caller='main',callee='loop'){
 const admission=admitSymbolicUnitLoop(doc,callee);
 const f=doc.functions.find(f=>f.name===caller);
 if(!f||caller===callee||f.ret!=='int'||f.params.some(t=>t!=='int')||![1,3].includes(f.blocks.length))throw Error('unsupported loop caller');
 const entry=f.blocks.find(b=>b.id===f.entry);
 let b=entry,guard=null,taken=null;
 if(f.blocks.length===3){
  const term=entry.term;
  if(term.op!=='branch'||term.yes.target===term.no.target||entry.params.length)throw Error('unsupported caller branch');
  const yes=f.blocks.find(b=>b.id===term.yes.target),no=f.blocks.find(b=>b.id===term.no.target);
  if(!yes||!no||yes===entry||no===entry||[yes,no].some(b=>b.params.length||b.term.op!=='return'))throw Error('unsupported caller arms');
  const arms=[yes,no].filter(b=>b.ops.at(-1)?.op==='Call'&&b.ops.at(-1).target===callee);
  if(arms.length!==1)throw Error('unique loop call arm required');
  b=arms[0];taken=b===yes;
  const other=taken?no:yes;
  if(other.ops.some(o=>o.op==='Call'))throw Error('opaque alternative caller arm');
  guard=entry.ops.at(-1);
  if(guard?.id!==term.condition||!['LessThanI64','LessThanOrEqualI64','GreaterThanI64','GreaterThanOrEqualI64','EqualI64','NotEqualI64'].includes(guard?.op))throw Error('unsupported caller comparison');
 }
 const target=b.ops.at(-1);
 if(b.params.length||target?.op!=='Call'||target.target!==callee||target.args.length!==1||b.term.op!=='return'||b.term.value!==target.id)throw Error('direct returned loop call required');
 const lines=['(set-option :timeout 5000)','(set-logic QF_NIA)','(define-fun valid ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))'];
 const defs=new Map();
 const args=f.params.map((_,i)=>{const v='a'+i;lines.push('(declare-const '+v+' Int)','(assert (valid '+v+'))');return v;});
 const read=id=>{if(!defs.has(id))throw Error('missing caller value');return defs.get(id);};
 const evaluate=o=>{
  if(o.type!=='int')throw Error('unsupported caller type');
  let v;
  if(o.op==='Argument')v=args[Number(o.integer)];
  else if(o.op==='ConstantI64'){const n=BigInt(o.integer);v=n<0n?'(- '+(-n)+')':String(n);}
  else {
   const op={CheckedAdd:'+',CheckedSubtract:'-',CheckedMultiply:'*'}[o.op];
   if(!op)throw Error('unsupported caller opcode');
   v='v'+o.id;
   lines.push('(declare-const '+v+' Int)','(assert (= '+v+' ('+op+' '+read(o.left)+' '+read(o.right)+')))','(assert (valid '+v+'))');
  }
  if(v===undefined)throw Error('missing caller argument');
  defs.set(o.id,v);
 };
 if(guard){
  entry.ops.slice(0,-1).forEach(evaluate);
  const op={LessThanI64:'<',LessThanOrEqualI64:'<=',GreaterThanI64:'>',GreaterThanOrEqualI64:'>=',EqualI64:'=',NotEqualI64:'distinct'}[guard.op];
  const predicate='('+op+' '+read(guard.left)+' '+read(guard.right)+')';
  lines.push('(assert '+(taken?predicate:'(not '+predicate+')')+')');
 }
 b.ops.slice(0,-1).forEach(evaluate);
 const bound=read(target.args[0]);
 lines.push('(echo "reachable")','(check-sat)','(echo "negative")','(push)','(assert (< '+bound+' 0))','(check-sat)','(pop)');
 return {schema:'atto-gradual-loop-caller-smt-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,caller,callee,call:target.id,argument:target.args[0],branch:guard?{block:entry.id,condition:guard.id,taken}:null,admission,script:lines.join('\n')+'\n',check_elision:false};
}
export function classifyLoopCallerSmt(model,out){
 if(typeof out!=='string'||!/^reachable\n(?:sat|unsat|unknown)\nnegative\n(?:sat|unsat|unknown)\n$/.test(out))throw Error('invalid caller transcript');
 const [,reach,,negative]=out.split('\n');
 if(reach==='unsat'&&negative==='sat')throw Error('inconsistent caller transcript');
 const status=reach==='sat'&&negative==='unsat'?'MODEL_PRECONDITION_PROVED_ONLY':reach==='sat'&&negative==='sat'?'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE':reach==='unsat'?'UNREACHABLE_NORMAL_CALL':'UNKNOWN';
 return {status,caller:model.caller,callee:model.callee,call:model.call,reachability:reach,negative,evidence:'model_only',check_elision:false};
}
