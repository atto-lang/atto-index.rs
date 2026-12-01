import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {buildLoopCallerSmt,classifyLoopCallerSmt} from '../formal/gradual_loop_caller_smt.mjs';
const c=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const jump=(target,args)=>({op:'jump',edge:{target,args}});
const block=(id,ops,term,params=[])=>({id,params,ops,term});
function fixture(op,reverse){
 const incoming=reverse?[1,0]:[0,1], params=[{id:2,type:'int'},{id:3,type:'int'}],n=reverse?3:2,i=reverse?2:3;
 const back=reverse?[6,n]:[n,6];
 return {schema:'atto-index-scalar-cfg-v1',producer:'synthetic',unit:'loop.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',
 functions:[{name:'loop',ret:'int',entry:'b0',params:['int'],blocks:[
  block('b0',[{id:0,type:'int',op:'Argument',integer:'0'},c(1,0)],jump('b1',incoming)),
  block('b1',[{id:4,type:'bool',op,left:i,right:n}],{op:'branch',condition:4,yes:{target:'b2',args:[]},no:{target:'b3',args:[]}},params),
  block('b2',[c(5,1),{id:6,type:'int',op:'CheckedAdd',left:i,right:5}],jump('b1',back)),
  block('b3',[],{op:'return',value:i})
 ]},{name:'main',ret:'int',entry:'b0',params:[],blocks:[block('b0',[c(0,0)],{op:'return',value:0})]}]};
}

const call=(id,arg)=>({id,type:'int',op:'Call',target:'loop',args:[arg]});
const cases=[
 [[c(0,0),call(1,0)],'sat','unsat'],
 [[c(0,'9223372036854775807'),call(1,0)],'sat','unsat'],
 [[c(0,-1),call(1,0)],'sat','sat'],
 [[c(0,-1),c(1,2),{id:2,type:'int',op:'CheckedAdd',left:0,right:1},call(3,2)],'sat','unsat'],
 [[c(0,'9223372036854775807'),c(1,1),{id:2,type:'int',op:'CheckedAdd',left:0,right:1},call(3,2)],'unsat','unsat']
];
for(const [ops,reach,negative] of cases){
 const doc=fixture('NotEqualI64',false);
 doc.functions[1].blocks[0].ops=ops;
 doc.functions[1].blocks[0].term.value=ops.at(-1).id;
 const m=buildLoopCallerSmt(doc);
 const p=spawnSync(process.argv[2],['-in','-smt2'],{input:m.script,encoding:'utf8',timeout:30000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.status,0,p.stderr);assert.equal(p.stderr,'');assert.equal(p.signal,null);
 assert.equal(p.stdout,'reachable\n'+reach+'\nnegative\n'+negative+'\n');
 const r=classifyLoopCallerSmt(m,p.stdout);
 assert.equal(r.status,reach==='unsat'?'UNREACHABLE_NORMAL_CALL':negative==='sat'?'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE':'MODEL_PRECONDITION_PROVED_ONLY');
 assert.equal(r.check_elision,false);
 assert.throws(()=>classifyLoopCallerSmt(m,'reachable\nunsat\nnegative\nsat\n'),/inconsistent/);
 assert.throws(()=>classifyLoopCallerSmt(m,p.stdout+'sat\n'),/invalid/);
}
console.log('LOOP_CALLER_SMT models=5 queries=10 MODEL_ONLY');
