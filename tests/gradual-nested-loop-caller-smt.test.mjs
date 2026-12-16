import {buildNestedCallerSmt,classifyNestedCallerSmt} from '../formal/gradual_nested_loop_caller_smt.mjs';
import {spawnSync} from 'node:child_process';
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

const call=(id,n,m)=>({id,type:'int',op:'Call',target:'nested',args:[n,m]});
const straight=(ops,params=[])=>({name:'caller',ret:'int',params,entry:'b0',blocks:[B('b0',ops,ret(ops.at(-1).id))]});
const guard=(op,taken,swap=false,both=false)=>({name:'caller',ret:'int',params:['int'],entry:'b0',blocks:[
 B('b0',[A(0,0),C(1,0),{...cmp(2,0,1),op}],br(2,'b1','b2')),
 ...(taken?[B('b1',[call(3,both?0:swap?1:0,both?0:swap?0:1)],ret(3)),B('b2',[C(4,0)],ret(4))]:[B('b1',[C(3,0)],ret(3)),B('b2',[call(4,both?0:swap?1:0,both?0:swap?0:1)],ret(4))])
]});
const cases=[
 ['safe',straight([C(0,2),C(1,3),call(2,0,1)]),['sat','unsat','unsat']],
 ['zero_max',straight([C(0,0),C(1,'9223372036854775807'),call(2,0,1)]),['sat','unsat','unsat']],
 ['negative_outer',straight([C(0,-1),C(1,3),call(2,0,1)]),['sat','sat','unsat']],
 ['negative_inner',straight([C(0,3),C(1,-1),call(2,0,1)]),['sat','unsat','sat']],
 ['negative_both',straight([C(0,-1),C(1,-2),call(2,0,1)]),['sat','sat','sat']],
 ['unconstrained',straight([A(0,0),A(1,1),call(2,0,1)],['int','int']),['sat','sat','sat']],
 ['positive_guard',guard('GreaterThanOrEqualI64',true),['sat','unsat','unsat']],
 ['complement_guard',guard('LessThanI64',false),['sat','unsat','unsat']],
 ['negative_outer_guard',guard('LessThanI64',true),['sat','sat','unsat']],
 ['negative_inner_guard',guard('LessThanI64',true,true),['sat','unsat','sat']],
 ['shared_bound_guard',guard('GreaterThanOrEqualI64',true,false,true),['sat','unsat','unsat']],
 ['prior_overflow',straight([C(0,'9223372036854775807'),C(1,1),add(2,0,1),call(3,2,1)]),['unsat','unsat','unsat']]
];
function document(f){const d=fixture([0,1,2],[0,1,2,3],false,false);d.functions.push(f);return d;}
const render=a=>['reachable',a[0],'negative_outer',a[1],'negative_inner',a[2]].join('\n')+'\n';
let models=0,controls=0;
for(const [name,f,expected] of cases){
 const m=buildNestedCallerSmt(document(f),'caller'),transcript=render(expected);
 if(process.argv[2]){
  const r=spawnSync(process.argv[2],['-in','-smt2'],{input:m.script,encoding:'utf8',timeout:45000,maxBuffer:1048576});
  if(r.error)throw r.error;need(r.status===0&&r.signal===null&&!r.stderr,'solver failure');need(r.stdout===transcript,'unexpected solver result '+name);
 }
 const x=classifyNestedCallerSmt(m,transcript);
 need(x.check_elision===false&&m.admission.preconditions.every(p=>p.status==='unproven'),'model scope');
 need(x.status===(expected[0]==='unsat'?'UNREACHABLE_NORMAL_CALL':expected.slice(1).every(v=>v==='unsat')?'MODEL_PRECONDITIONS_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE'),'classification');
 for(const bad of [transcript.slice(0,-1),transcript+'sat\n',render(['unsat','sat','unsat']),render(['unsat','unsat','sat'])]){
  let threw=false;try{classifyNestedCallerSmt(m,bad)}catch{threw=true}need(threw,'invalid transcript accepted');controls++;
 }
 need(classifyNestedCallerSmt(m,render(['sat','unknown','unsat'])).status==='UNKNOWN','unknown accepted as proof');controls++;
 if(typeof emitModel==='function')emitModel(name,m.script,transcript);
 models++;
}
const bad=structuredClone(cases[0][1]);bad.blocks[0].term.value=0;
let threw=false;try{buildNestedCallerSmt(document(bad),'caller')}catch{threw=true}need(threw,'non-returned call accepted');controls++;
const mult=straight([C(0,2),C(1,3),{...add(2,0,1),op:'CheckedMultiply'},call(3,2,1)]);
threw=false;try{buildNestedCallerSmt(document(mult),'caller')}catch{threw=true}need(threw,'nonlinear operation accepted');controls++;
need(models===12&&controls===62,'inventory');
console.log('NESTED_CALLER_MODELS models='+models+' queries=36 controls='+controls+' '+(process.argv[2]?'SOLVER_EXECUTED':'EXPECTED_TRANSCRIPTS_ONLY')+' MODEL_ONLY');
