// Conditional reference-model admission, not proof of arbitrary source or check elimination.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
export function admitAffineLoop(doc,selected='accumulate'){
 const need=(p,m)=>{if(!p)throw Error('affine loop: '+m)};
 need(doc&&Array.isArray(doc.functions)&&doc.functions.length<=65,'function budget');
 let blocks=0,defs=0;
 for(const f of doc.functions){
  need(f&&Array.isArray(f.blocks)&&(blocks+=f.blocks.length)<=128,'block budget');
  for(const b of f.blocks)need(b&&Array.isArray(b.ops)&&Array.isArray(b.params)&&(defs+=b.ops.length+b.params.length)<=4096,'definition budget');
 }
 need(verifyScalarCfg(doc).uses<=16384,'use budget');
 const f=doc.functions.find(f=>f.name===selected);
 need(f&&f.ret==='int'&&f.params.length===2&&f.params.every(t=>t==='int')&&f.blocks.length===4,'two-argument four-block loop');
 const map=new Map(f.blocks.map(b=>[b.id,b])),entry=map.get(f.entry);
 const literal=(o,v)=>o.op==='ConstantI64'&&BigInt(o.integer)===v;
 need(entry.ops.length===3&&entry.term.op==='jump','entry shape');
 const nArg=entry.ops.find(o=>o.op==='Argument'&&o.integer==='0');
 const aArg=entry.ops.find(o=>o.op==='Argument'&&o.integer==='1');
 const zero=entry.ops.find(o=>literal(o,0n));
 need(nArg&&aArg&&zero,'distinct argument identities and zero initializer');
 const h=map.get(entry.term.edge.target),inbound=entry.term.edge.args;
 need(h.params.length===3&&h.params.every(p=>p.type==='int')&&h.ops.length===1&&h.term.op==='branch','header shape');
 const ns=inbound.indexOf(nArg.id),is=inbound.indexOf(zero.id),as=inbound.indexOf(aArg.id);
 need(ns>=0&&is>=0&&as>=0&&new Set([ns,is,as]).size===3,'carried identities');
 const n=h.params[ns].id,i=h.params[is].id,a=h.params[as].id,cmp=h.ops[0];
 need(cmp.op==='LessThanI64'&&cmp.left===i&&cmp.right===n&&h.term.condition===cmp.id,'strict counter guard');
 const body=map.get(h.term.yes.target),exit=map.get(h.term.no.target);
 need(new Set([entry.id,h.id,body.id,exit.id]).size===4&&body.params.length===0&&exit.params.length===0,'distinct edges');
 need(body.ops.length>=3&&body.ops.length<=4&&body.term.op==='jump'&&body.term.edge.target===h.id,'body shape');
 const ones=body.ops.filter(o=>literal(o,1n)),adds=body.ops.filter(o=>o.op==='CheckedAdd');
 need(ones.length>=1&&ones.length<=2&&adds.length===2&&ones.length+adds.length===body.ops.length,'only unit checked increments');
 const oneIds=new Set(ones.map(o=>o.id));
 const inc=v=>adds.filter(o=>(o.left===v&&oneIds.has(o.right))||(o.right===v&&oneIds.has(o.left)));
 const ic=inc(i),ac=inc(a);
 need(ic.length===1&&ac.length===1&&ic[0].id!==ac[0].id,'independent counter and accumulator increments');
 need(ones.every(o=>adds.some(v=>v.left===o.id||v.right===o.id)),'unused unit literal');
 const back=body.term.edge.args;
 need(back[ns]===n&&back[is]===ic[0].id&&back[as]===ac[0].id,'exact parallel backedge');
 need(exit.ops.length===0&&exit.term.op==='return'&&exit.term.value===a,'returns carried accumulator');
 return {schema:'atto-gradual-affine-loop-admission-v1',producer:doc.producer,unit:doc.unit,source_sha256:doc.source_sha256,selected,
  bound:n,counter:i,accumulator:a,bound_argument:nArg.id,initial_argument:aArg.id,counter_increment:ic[0].id,accumulator_increment:ac[0].id,
  reference:'gradual_loop_carried_affine.smt2',preconditions:[{relation:'nonnegative_i64',argument_index:0,status:'unproven'},{relation:'signed_i64_sum_representable',argument_indices:[1,0],status:'unproven'}],
  status:'CONDITIONAL_MODEL_CANDIDATE',evidence:'model_only',check_elision:false};
}
