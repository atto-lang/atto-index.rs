// Model-only proof candidate for one direct call into an admitted symbolic loop.
// Caller must be straight-line, with checked arithmetic and no opaque calls.
import {admitSymbolicUnitLoop} from './gradual_unit_loop_smt.mjs';
export function buildLoopCallerSmt(doc,caller='main',callee='loop'){
 const admission=admitSymbolicUnitLoop(doc,callee);
 const f=doc.functions.find(f=>f.name===caller);
 if(!f||caller===callee||f.ret!=='int'||f.params.some(t=>t!=='int')||f.blocks.length!==1)throw Error('unsupported loop caller');
 const b=f.blocks[0],target=b.ops.at(-1);
 if(b.params.length||target?.op!=='Call'||target.target!==callee||target.args.length!==1||b.term.op!=='return'||b.term.value!==target.id)throw Error('direct returned loop call required');
 const lines=['(set-option :timeout 5000)','(set-logic QF_NIA)','(define-fun valid ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))'];
 const defs=new Map();
 const args=f.params.map((_,i)=>{const v='a'+i;lines.push('(declare-const '+v+' Int)','(assert (valid '+v+'))');return v;});
 const read=id=>{if(!defs.has(id))throw Error('missing caller value');return defs.get(id);};
 for(const o of b.ops.slice(0,-1)){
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
  defs.set(o.id,v);
 }
 const bound=read(target.args[0]);
 lines.push('(echo "reachable")','(check-sat)','(echo "negative")','(push)','(assert (< '+bound+' 0))','(check-sat)','(pop)');
 return {schema:'atto-gradual-loop-caller-smt-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,caller,callee,call:target.id,argument:target.args[0],admission,script:lines.join('\n')+'\n',check_elision:false};
}
export function classifyLoopCallerSmt(model,out){
 if(typeof out!=='string'||!/^reachable\n(?:sat|unsat|unknown)\nnegative\n(?:sat|unsat|unknown)\n$/.test(out))throw Error('invalid caller transcript');
 const [,reach,,negative]=out.split('\n');
 if(reach==='unsat'&&negative==='sat')throw Error('inconsistent caller transcript');
 const status=reach==='sat'&&negative==='unsat'?'MODEL_PRECONDITION_PROVED_ONLY':reach==='sat'&&negative==='sat'?'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE':reach==='unsat'?'UNREACHABLE_NORMAL_CALL':'UNKNOWN';
 return {status,caller:model.caller,callee:model.callee,call:model.call,reachability:reach,negative,evidence:'model_only',check_elision:false};
}
