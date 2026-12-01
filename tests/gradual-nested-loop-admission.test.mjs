import {admitNestedLoop} from '../formal/gradual_nested_loop_admission.mjs';
const need=(ok,m)=>{if(!ok)throw Error(m)};
const C=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const A=(id,n)=>({id,type:'int',op:'Argument',integer:String(n)});
const add=(id,left,right)=>({id,type:'int',op:'CheckedAdd',left,right});
const J=(target,args)=>({op:'jump',edge:{target,args}});
const B=(id,ops,term,params=[])=>({id,params,ops,term});
const cmp=(id,left,right)=>({id,type:'bool',op:'LessThanI64',left,right});
const br=(condition,yes,no)=>({op:'branch',condition,yes:{target:yes,args:[]},no:{target:no,args:[]}});
const ret=value=>({op:'return',value});
const perm=a=>a.length===0?[[]]:a.flatMap((v,i)=>perm(a.filter((_,j)=>j!==i)).map(b=>[v,...b]));
const ids=(n,count)=>Array.from({length:count},(_,i)=>({id:n+i,type:'int'}));
function fixture(o,k,commuteInner,commuteOuter){
 const [n,m,i]=[0,1,2].map(v=>3+o.indexOf(v));
 const [nn,mm,ii,j]=[0,1,2,3].map(v=>8+k.indexOf(v));
 return {schema:'atto-index-scalar-cfg-v1',producer:'synthetic',unit:'nested.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',functions:[
  {name:'nested',ret:'int',params:['int','int'],entry:'b0',blocks:[
   B('b0',[A(0,0),A(1,1),C(2,0)],J('b1',o.map(v=>[0,1,2][v]))),
   B('b1',[cmp(6,i,n)],br(6,'b2','b6'),ids(3,3)),
   B('b2',[C(7,0)],J('b3',k.map(v=>[n,m,i,7][v]))),
   B('b3',[cmp(12,j,mm)],br(12,'b4','b5'),ids(8,4)),
   B('b4',[C(13,1),commuteInner?add(14,13,j):add(14,j,13)],J('b3',k.map(v=>[nn,mm,ii,14][v]))),
   B('b5',[C(15,1),commuteOuter?add(16,15,ii):add(16,ii,15)],J('b1',o.map(v=>[nn,mm,16][v]))),
   B('b6',[],ret(i))
  ]},
  {name:'main',ret:'int',params:[],entry:'b0',blocks:[B('b0',[C(0,0)],ret(0))]}
 ]};
}
let accepted=0,rejected=0;
for(const o of perm([0,1,2]))for(const k of perm([0,1,2,3]))for(const ci of [false,true])for(const co of [false,true]){
 const d=fixture(o,k,ci,co),r=admitNestedLoop(d);
 need(r.outer.counter===3+o.indexOf(2)&&r.outer.bound===3+o.indexOf(0)&&r.inner.counter===8+k.indexOf(3)&&r.inner.bound===8+k.indexOf(1),'role identity');
 need(r.status==='CONDITIONAL_MODEL_CANDIDATE'&&r.check_elision===false&&r.preconditions.every(p=>p.status==='unproven'),'conditional scope');
 accepted++;
}
const mutants=[
 b=>b[0].ops[1].integer='0',
 b=>b[0].ops[2].integer='1',
 b=>b[0].term.edge.args=[0,0,2],
 b=>b[1].ops[0].op='LessThanOrEqualI64',
 b=>b[1].ops[0].right=4,
 b=>b[2].ops[0].integer='1',
 b=>b[2].term.edge.args=[3,4,5,5],
 b=>b[2].term.edge.args=[4,3,5,7],
 b=>b[3].ops[0].op='NotEqualI64',
 b=>b[3].ops[0].right=8,
 b=>b[3].term.yes.target='b5',
 b=>b[4].ops[0].integer='2',
 b=>b[4].ops[1].op='CheckedSubtract',
 b=>b[4].ops[1].left=10,
 b=>b[4].term.edge.args=[8,9,10,11],
 b=>b[4].term.edge.args=[8,9,14,14],
 b=>b[5].ops[0].integer='0',
 b=>b[5].ops[1].left=11,
 b=>b[5].term.edge.args=[8,9,10],
 b=>b[5].term.edge.args=[9,8,16],
 b=>b[6].term.value=3,
 b=>b[6].ops.push(C(17,0))
];
for(const mutate of mutants){
 const d=fixture([0,1,2],[0,1,2,3],false,false);mutate(d.functions[0].blocks);
 let threw=false;try{admitNestedLoop(d)}catch{threw=true}
 need(threw,'accepted mutant '+rejected);rejected++;
}
need(accepted===576&&rejected===22,'inventory');
console.log('NESTED_LOOP_ADMISSION_PASS accepted='+accepted+' rejected='+rejected+' CONDITIONAL_MODEL_ONLY');

/* The model identifies roles by SSA edges, not by serialization order or numeric IDs. */
function relabelNested(doc,rotation,reverse,mode){
 const f=doc.functions[0], total=f.blocks.reduce((n,b)=>n+b.params.length+b.ops.length,0);
 const value=id=>mode===0?(id+5)%total:total-1-id;
 const block=id=>'label_'+id.slice(1);
 f.entry=block(f.entry);
 for(const b of f.blocks){
  b.id=block(b.id);
  for(const p of b.params)p.id=value(p.id);
  for(const op of b.ops){
   op.id=value(op.id);
   for(const key of ['left','right'])if(Object.hasOwn(op,key))op[key]=value(op[key]);
  }
  const t=b.term;
  if(t.op==='return')t.value=value(t.value);
  if(t.op==='branch')t.condition=value(t.condition);
  const edges=t.op==='jump'?[t.edge]:t.op==='branch'?[t.yes,t.no]:[];
  for(const edge of edges){edge.target=block(edge.target);edge.args=edge.args.map(value);}
 }
 f.blocks=f.blocks.slice(rotation).concat(f.blocks.slice(0,rotation));
 if(reverse)f.blocks.reverse();
 return value;
}
let relabelAccepted=0,relabelRejected=0;
for(const o of perm([0,1,2]))for(const k of perm([0,1,2,3]))
for(const ci of [false,true])for(const co of [false,true])
for(let rotation=0;rotation<7;rotation++)for(const reverse of [false,true])for(const mode of [0,1]){
 const doc=fixture(o,k,ci,co),value=relabelNested(doc,rotation,reverse,mode);
 const r=admitNestedLoop(doc);
 need(r.outer.header==='label_1'&&r.inner.header==='label_3','block identity after relabel');
 need(r.outer.counter===value(3+o.indexOf(2))&&r.outer.bound===value(3+o.indexOf(0))&&r.inner.counter===value(8+k.indexOf(3))&&r.inner.bound===value(8+k.indexOf(1)),'renamed role identity');
 need(r.outer.increment===value(16)&&r.inner.increment===value(14)&&r.inner.reset===value(7),'renamed transition identity');
 need(r.check_elision===false&&r.evidence==='model_only'&&r.preconditions.every(p=>p.status==='unproven'),'conditional scope after relabel');
 relabelAccepted++;
}
for(const mutate of mutants)for(let rotation=0;rotation<7;rotation++)
for(const reverse of [false,true])for(const mode of [0,1]){
 const doc=fixture([0,1,2],[0,1,2,3],false,false);
 mutate(doc.functions[0].blocks);
 relabelNested(doc,rotation,reverse,mode);
 let rejected=false;
 try{admitNestedLoop(doc)}catch{rejected=true;}
 need(rejected,'mutant accepted after relabel '+relabelRejected);
 relabelRejected++;
}
need(relabelAccepted===16128&&relabelRejected===616,'relabel inventory');
console.log('NESTED_LOOP_RELABEL_PASS accepted='+relabelAccepted+' rejected='+relabelRejected+' CONDITIONAL_MODEL_ONLY');
