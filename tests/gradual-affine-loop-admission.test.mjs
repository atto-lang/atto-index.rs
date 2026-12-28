import {admitAffineLoop} from '../formal/gradual_affine_loop_admission.mjs';
const need=(ok,m)=>{if(!ok)throw Error(m)};
const C=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const A=(id,n)=>({id,type:'int',op:'Argument',integer:String(n)});
const add=(id,left,right)=>({id,type:'int',op:'CheckedAdd',left,right});
const J=(target,args)=>({op:'jump',edge:{target,args}});
const B=(id,ops,term,params=[])=>({id,params,ops,term});
const permutations=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
function fixture(order,split,reverse,commute){
 const n=3+order.indexOf(0),i=3+order.indexOf(1),a=3+order.indexOf(2);
 const body=[C(7,1)];
 if(split)body.push(C(8,1));
 const k=split?9:8,oneA=split?8:7;
 const first=reverse?a:i,second=reverse?i:a;
 const one=v=>v===a?oneA:7;
 for(const [id,v] of [[k,first],[k+1,second]])body.push(commute?add(id,one(v),v):add(id,v,one(v)));
 const ic=reverse?k+1:k,ac=reverse?k:k+1;
 return {schema:'atto-index-scalar-cfg-v1',producer:'synthetic',unit:'affine.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',functions:[
  {name:'accumulate',ret:'int',entry:'b0',params:['int','int'],blocks:[
   B('b0',[A(0,0),A(1,1),C(2,0)],J('b1',order.map(v=>[0,2,1][v]))),
   B('b1',[{id:6,type:'bool',op:'LessThanI64',left:i,right:n}],{op:'branch',condition:6,yes:{target:'b2',args:[]},no:{target:'b3',args:[]}},[3,4,5].map(id=>({id,type:'int'}))),
   B('b2',body,J('b1',order.map(v=>[n,ic,ac][v]))),
   B('b3',[],{op:'return',value:a})
  ]},
  {name:'main',ret:'int',entry:'b0',params:[],blocks:[B('b0',[C(0,0)],{op:'return',value:0})]}
 ]};
}
let accepted=0,rejected=0;
for(const o of permutations)for(const split of [false,true])for(const rev of [false,true])for(const commute of [false,true]){
 const d=fixture(o,split,rev,commute),r=admitAffineLoop(d);
 need(r.status==='CONDITIONAL_MODEL_CANDIDATE'&&r.check_elision===false,'conditional admission');
 need(r.bound===3+o.indexOf(0)&&r.counter===3+o.indexOf(1)&&r.accumulator===3+o.indexOf(2),'role identity');
 need(r.preconditions.length===2&&r.preconditions.every(p=>p.status==='unproven'),'unproven preconditions');
 accepted++;
}
const mutants=[
 b=>b[0].term.edge.args=[0,2,2],
 b=>b[0].ops[2].integer='1',
 b=>b[0].ops[1].integer='0',
 b=>b[1].ops[0].op='LessThanOrEqualI64',
 b=>b[1].ops[0].op='NotEqualI64',
 b=>b[1].ops[0].left=5,
 b=>b[1].ops[0].right=5,
 b=>b[2].ops[0].integer='2',
 b=>b[2].ops[1].op='CheckedSubtract',
 b=>b[2].ops[2].left=4,
 b=>b[2].ops[2].right=8,
 b=>b[2].term.edge.args=[8,8,9],
 b=>b[2].term.edge.args=[3,9,8],
 b=>b[2].term.edge.args=[3,4,9],
 b=>b[2].term.edge.args=[3,8,5],
 b=>b[3].term.value=4,
 b=>b[1].term.yes.target='b3',
 b=>b[2].ops.push(C(10,0))
];
for(const mutate of mutants){
 const d=fixture(permutations[0],false,false,false);mutate(d.functions[0].blocks);
 let threw=false;try{admitAffineLoop(d)}catch{threw=true}
 need(threw,'accepted mutant '+rejected);rejected++;
}
need(accepted===48&&rejected===18,'inventory');
console.log('AFFINE_LOOP_ADMISSION_PASS accepted='+accepted+' rejected='+rejected+' CONDITIONAL_MODEL_ONLY');
