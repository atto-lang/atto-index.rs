// Narrow inductive proof candidate for a verified constant-bound unit-step loop.
// No heap, effects, generic invariant synthesis, or check-removal authority.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
export function buildUnitLoopSmt(doc,selected='main'){
  const need=(ok,m)=>{if(!ok)throw Error('loop model: '+m)};
  need(doc&&Array.isArray(doc.functions)&&doc.functions.length<=65,'function budget');
  let blocks=0,defs=0;
  for(const f of doc.functions){
    need(f&&Array.isArray(f.blocks)&&(blocks+=f.blocks.length)<=128,'block budget');
    for(const b of f.blocks)need(b&&Array.isArray(b.ops)&&Array.isArray(b.params)&&
      (defs+=b.ops.length+b.params.length)<=4096,'definition budget');
  }
  const inventory=verifyScalarCfg(doc);
  need(inventory.uses<=16384,'use budget');
  const f=doc.functions.find(f=>f.name===selected);
  need(f&&f.ret==='int'&&f.params.length===0&&f.blocks.length===4,'four-block closed int loop required');
  const map=new Map(f.blocks.map(b=>[b.id,b]));
  const entry=map.get(f.entry);
  const literal=(o,v)=>o?.op==='ConstantI64'&&BigInt(o.integer)===v;
  need(entry.params.length===0&&entry.ops.length===1&&literal(entry.ops[0],0n)&&entry.term.op==='jump','zero initialization');
  const h=map.get(entry.term.edge.target);
  need(h.params.length===1&&h.params[0].type==='int'&&entry.term.edge.args[0]===entry.ops[0].id&&h.ops.length===2&&h.term.op==='branch','loop header');
  const i=h.params[0].id, [limit,cmp]=h.ops;
  need(limit.op==='ConstantI64'&&BigInt(limit.integer)>=0n,'nonnegative constant limit');
  need(['LessThanI64','NotEqualI64'].includes(cmp.op)&&cmp.left===i&&cmp.right===limit.id&&h.term.condition===cmp.id,'strict or inequality guard');
  const work=map.get(h.term.yes.target),done=map.get(h.term.no.target);
  need(new Set([entry.id,h.id,work.id,done.id]).size===4&&work.params.length===0&&done.params.length===0,'unique loop edges');
  need(work.ops.length===2&&literal(work.ops[0],1n)&&work.ops[1].op==='CheckedAdd'&&
    work.ops[1].left===i&&work.ops[1].right===work.ops[0].id&&work.term.op==='jump'&&
    work.term.edge.target===h.id&&work.term.edge.args[0]===work.ops[1].id,'unit increment backedge');
  need(done.ops.length===0&&done.term.op==='return'&&done.term.value===i,'exit returns induction value');
  const n=BigInt(limit.integer).toString(),guard=cmp.op==='LessThanI64'?'(< i n)':'(distinct i n)';
  const checks=[
    ['init','(not (inv 0))','unsat'],
    ['guard','(and (inv i) g (not (< i n)))','unsat'],
    ['increment','(and (inv i) g (not (valid (+ i 1))))','unsat'],
    ['backedge','(and (inv i) g (not (inv (+ i 1))))','unsat'],
    ['exit','(and (inv i) (not g) (distinct i n))','unsat'],
    ['ranking','(and (inv i) g (or (< (- n (+ i 1)) 0) (>= (- n (+ i 1)) (- n i))))','unsat'],
    ['entry_reachable','(inv 0)','sat'],
    ['guard_reachable','(and (inv i) g)',n==='0'?'unsat':'sat'],
    ['exit_reachable','(and (inv i) (not g))','sat'],
  ];
  const script=['(set-option :timeout 5000)','(set-logic QF_LIA)','(declare-const i Int)',
    '(define-fun n () Int '+n+')',
    '(define-fun valid ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))',
    '(define-fun inv ((x Int)) Bool (and (valid x) (<= 0 x) (<= x n)))',
    '(define-fun g () Bool '+guard+')',
    ...checks.flatMap(([name,p])=>['(echo "'+name+'")','(push)','(assert '+p+')','(check-sat)','(pop)'])].join('\n')+'\n';
  return {schema:'atto-gradual-unit-loop-smt-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,selected,
    induction:i,increment:work.ops[1].id,limit:n,guard:cmp.op,script,expected:checks.flatMap(([name,,status])=>[name,status]).join('\n')+'\n',evidence:'model_only',check_elision:false};
}
export function classifyUnitLoopSmt(model,transcript){
  if(typeof transcript!=='string'||transcript!==model.expected)throw Error('loop model: incomplete or unexpected solver result');
  return {status:'MODEL_INDUCTION_PROVED_ONLY',limit:model.limit,obligations:6,reachability_controls:3,check_elision:false};
}

// Symbolic bound: exact carried SSA identity, never assume the caller precondition.
// The source-free symbolic model is conditional on n >= 0.
export function admitSymbolicUnitLoop(doc,selected){
  const need=(ok,m)=>{if(!ok)throw Error('symbolic loop: '+m)};
  need(doc&&Array.isArray(doc.functions)&&doc.functions.length<=65,'function budget');
  let blocks=0,defs=0;
  for(const f of doc.functions){
    need(f&&Array.isArray(f.blocks)&&(blocks+=f.blocks.length)<=128,'block budget');
    for(const b of f.blocks)need(b&&Array.isArray(b.ops)&&Array.isArray(b.params)&&
      (defs+=b.ops.length+b.params.length)<=4096,'definition budget');
  }
  need(verifyScalarCfg(doc).uses<=16384,'use budget');
  const f=doc.functions.find(f=>f.name===selected);
  need(f&&f.ret==='int'&&f.params.length===1&&f.params[0]==='int'&&f.blocks.length===4,'one-argument four-block loop');
  const map=new Map(f.blocks.map(b=>[b.id,b])),entry=map.get(f.entry);
  const literal=(o,v)=>o?.op==='ConstantI64'&&BigInt(o.integer)===v;
  need(entry.ops.length===2&&entry.term.op==='jump','entry');
  const arg=entry.ops.find(o=>o.op==='Argument'&&o.integer==='0');
  const zero=entry.ops.find(o=>literal(o,0n));
  need(arg&&zero,'argument and zero initializer');
  const h=map.get(entry.term.edge.target),incoming=entry.term.edge.args;
  need(h.params.length===2&&h.params.every(p=>p.type==='int')&&h.ops.length===1&&h.term.op==='branch','header');
  const ai=incoming.indexOf(arg.id),ii=incoming.indexOf(zero.id);
  need(ai>=0&&ii>=0&&ai!==ii,'initial carried SSA identity');
  const n=h.params[ai].id,i=h.params[ii].id,cmp=h.ops[0];
  need(['LessThanI64','NotEqualI64'].includes(cmp.op)&&cmp.left===i&&cmp.right===n&&h.term.condition===cmp.id,'guard');
  const work=map.get(h.term.yes.target),done=map.get(h.term.no.target);
  need(new Set([entry.id,h.id,work.id,done.id]).size===4&&work.params.length===0&&done.params.length===0,'unique edges');
  need(work.ops.length===2&&literal(work.ops[0],1n)&&work.ops[1].op==='CheckedAdd'&&
    work.ops[1].left===i&&work.ops[1].right===work.ops[0].id&&work.term.op==='jump'&&
    work.term.edge.target===h.id,'increment');
  const back=work.term.edge.args;
  need(back[ai]===n&&back[ii]===work.ops[1].id,'immutable bound and exact backedge');
  need(done.ops.length===0&&done.term.op==='return'&&done.term.value===i,'exit');
  return {schema:'atto-gradual-symbolic-loop-admission-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,
    selected,induction:i,bound:n,argument:arg.id,increment:work.ops[1].id,guard:cmp.op,
    status:'CONDITIONAL_MODEL_CANDIDATE',precondition:{argument_index:0,relation:'nonnegative_i64',status:'unproven'},
    evidence:'model_only',check_elision:false};
}
