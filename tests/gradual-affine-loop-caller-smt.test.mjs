import {buildAffineCallerSmt,classifyAffineCallerSmt} from '../formal/gradual_affine_loop_caller_smt.mjs';
import {spawnSync} from 'node:child_process';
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

const call=(id,n,a)=>({id,type:'int',op:'Call',target:'accumulate',args:[n,a]});
const ret=value=>({op:'return',value});
const cmp=(id,op,left,right)=>({id,type:'bool',op,left,right});
const br=(condition,yes,no)=>({op:'branch',condition,yes:{target:yes,args:[]},no:{target:no,args:[]}});
const straight=(ops,params=[])=>({name:'caller',ret:'int',params,entry:'b0',blocks:[B('b0',ops,ret(ops.at(-1).id))]});
const guarded=(op,taken,wrong=false)=>({name:'caller',ret:'int',params:['int'],entry:'b0',blocks:[
 B('b0',[A(0,0),C(1,0),cmp(2,op,0,1)],br(2,'b1','b2')),
 ...(taken?[B('b1',[call(3,wrong?1:0,1)],ret(3)),B('b2',[C(4,0)],ret(4))]:[B('b1',[C(3,0)],ret(3)),B('b2',[call(4,wrong?1:0,1)],ret(4))])
]});
const cases=[
 ['safe',straight([C(0,2),C(1,40),call(2,0,1)]),['sat','unsat','unsat']],
 ['negative',straight([C(0,-1),C(1,0),call(2,0,1)]),['sat','sat','unsat']],
 ['overflow',straight([C(0,1),C(1,'9223372036854775807'),call(2,0,1)]),['sat','unsat','sat']],
 ['underflow',straight([C(0,-1),C(1,'-9223372036854775808'),call(2,0,1)]),['sat','sat','sat']],
 ['unconstrained',straight([A(0,0),A(1,1),call(2,0,1)],['int','int']),['sat','sat','sat']],
 ['positive_guard',guarded('GreaterThanOrEqualI64',true),['sat','unsat','unsat']],
 ['complement_guard',guarded('LessThanI64',false),['sat','unsat','unsat']],
 ['negative_guard',guarded('LessThanI64',true),['sat','sat','unsat']],
 ['guarded_wrong_argument',guarded('LessThanI64',true,true),['sat','unsat','unsat']],
 ['prior_overflow',straight([C(0,'9223372036854775807'),C(1,1),add(2,0,1),call(3,2,1)]),['unsat','unsat','unsat']]
];
function document(f){const d=fixture(permutations[0],false,false,false);d.functions.push(f);return d;}
const render=a=>['reachable',a[0],'negative_bound',a[1],'sum_out_of_range',a[2]].join('\n')+'\n';
let models=0,controls=0;
for(const [name,f,expected] of cases){
 const m=buildAffineCallerSmt(document(f),'caller'),transcript=render(expected);
 if(process.argv[2]){
  const r=spawnSync(process.argv[2],['-in','-smt2'],{input:m.script,encoding:'utf8',timeout:45000,maxBuffer:1048576});
  if(r.error)throw r.error;need(r.status===0&&r.signal===null&&!r.stderr,'solver failure');need(r.stdout===transcript,'unexpected solver result '+name);
 }
 const x=classifyAffineCallerSmt(m,transcript);
 need(x.check_elision===false&&m.admission.preconditions.every(p=>p.status==='unproven'),'model scope');
 need(x.status===(expected[0]==='unsat'?'UNREACHABLE_NORMAL_CALL':expected.slice(1).every(v=>v==='unsat')?'MODEL_PRECONDITIONS_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE'),'classification');
 for(const bad of [transcript.slice(0,-1),transcript+'sat\n',render(['unsat','sat','unsat']),render(['unsat','unsat','sat'])]){
  let threw=false;try{classifyAffineCallerSmt(m,bad)}catch{threw=true}need(threw,'invalid transcript accepted');controls++;
 }
 need(classifyAffineCallerSmt(m,render(['sat','unknown','unsat'])).status==='UNKNOWN','unknown accepted as proof');controls++;
 if(typeof emitModel==='function')emitModel(name,m.script,transcript);
 models++;
}
const bad=structuredClone(cases[0][1]);bad.blocks[0].term.value=0;
let threw=false;try{buildAffineCallerSmt(document(bad),'caller')}catch{threw=true}need(threw,'non-returned call accepted');controls++;
need(models===10&&controls===51,'inventory');
console.log('AFFINE_CALLER_MODELS models='+models+' queries=30 controls='+controls+' '+(process.argv[2]?'SOLVER_EXECUTED':'EXPECTED_TRANSCRIPTS_ONLY')+' MODEL_ONLY');
