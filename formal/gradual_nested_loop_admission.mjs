// Narrow normal-flow nested-loop admission to the independent unit-loop model.
// Structural correspondence only; bounds must be proved separately.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
export function admitNestedLoop(doc,selected='nested'){
 const need=(p,m)=>{if(!p)throw Error('nested loop: '+m)};
 need(doc&&Array.isArray(doc.functions)&&doc.functions.length<=65,'function budget');
 let blocks=0,defs=0;
 for(const f of doc.functions){
  need(f&&Array.isArray(f.blocks)&&(blocks+=f.blocks.length)<=128,'block budget');
  for(const b of f.blocks)need(b&&Array.isArray(b.ops)&&Array.isArray(b.params)&&(defs+=b.ops.length+b.params.length)<=4096,'definition budget');
 }
 need(verifyScalarCfg(doc).uses<=16384,'use budget');
 const f=doc.functions.find(f=>f.name===selected);
 need(f&&f.ret==='int'&&f.params.length===2&&f.params.every(t=>t==='int')&&f.blocks.length===7,'two-argument seven-block loop');
 const map=new Map(f.blocks.map(b=>[b.id,b])),entry=map.get(f.entry);
 const literal=(o,v)=>o?.op==='ConstantI64'&&BigInt(o.integer)===v;
 const roles=(edge,ids,count)=>{
  const h=map.get(edge.target);
  need(h.params.length===count&&h.params.every(p=>p.type==='int'),'header parameters');
  const slots=ids.map(id=>edge.args.indexOf(id));
  need(slots.every(i=>i>=0)&&new Set(slots).size===count,'unique incoming roles');
  return {h,slots,ids:slots.map(i=>h.params[i].id)};
 };
 const guard=(h,i,n)=>{
  const o=h.ops[0];
  need(h.ops.length===1&&h.term.op==='branch'&&o.op==='LessThanI64'&&o.left===i&&o.right===n&&h.term.condition===o.id,'strict loop guard');
  return [map.get(h.term.yes.target),map.get(h.term.no.target)];
 };
 const increment=(b,i)=>{
  need(b.params.length===0&&b.ops.length===2&&literal(b.ops[0],1n)&&b.ops[1].op==='CheckedAdd','unit checked increment');
  const [one,add]=b.ops;
  need((add.left===i&&add.right===one.id)||(add.right===i&&add.left===one.id),'increment operand identity');
  need(b.term.op==='jump','increment backedge');
  return add.id;
 };
 const exact=(edge,h,slots,values)=>need(edge.target===h.id&&slots.every((slot,i)=>edge.args[slot]===values[i]),'exact parallel backedge');
 need(entry.ops.length===3&&entry.term.op==='jump','entry shape');
 const na=entry.ops.find(o=>o.op==='Argument'&&o.integer==='0');
 const ma=entry.ops.find(o=>o.op==='Argument'&&o.integer==='1');
 const zero=entry.ops.find(o=>literal(o,0n));
 need(na&&ma&&zero,'arguments and zero outer initializer');
 const outer=roles(entry.term.edge,[na.id,ma.id,zero.id],3),[n,m,i]=outer.ids;
 const [init,exit]=guard(outer.h,i,n);
 need(init.params.length===0&&init.ops.length===1&&literal(init.ops[0],0n)&&init.term.op==='jump','inner reset to zero');
 const inner=roles(init.term.edge,[n,m,i,init.ops[0].id],4),[nn,mm,ii,j]=inner.ids;
 const [work,advance]=guard(inner.h,j,mm);
 need(new Set([entry.id,outer.h.id,init.id,inner.h.id,work.id,advance.id,exit.id]).size===7,'distinct blocks');
 const ji=increment(work,j),oi=increment(advance,ii);
 exact(work.term.edge,inner.h,inner.slots,[nn,mm,ii,ji]);
 exact(advance.term.edge,outer.h,outer.slots,[nn,mm,oi]);
 need(exit.params.length===0&&exit.ops.length===0&&exit.term.op==='return'&&exit.term.value===i,'return outer induction value');
 return {schema:'atto-gradual-nested-loop-admission-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,selected,
  outer:{header:outer.h.id,bound:n,counter:i,increment:oi},inner:{header:inner.h.id,bound:mm,counter:j,increment:ji,reset:init.ops[0].id},
  reference:'gradual_nested_unit_loop.smt2',preconditions:[0,1].map(argument_index=>({argument_index,relation:'nonnegative_i64',status:'unproven'})),
  status:'CONDITIONAL_MODEL_CANDIDATE',evidence:'model_only',check_elision:false};
}
