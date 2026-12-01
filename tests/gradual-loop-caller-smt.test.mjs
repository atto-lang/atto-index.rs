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

const arg=(id,n)=>({id,type:'int',op:'Argument',integer:String(n)});
function guarded(op,taken,bound='argument'){
 const doc=fixture('NotEqualI64',false),f=doc.functions[1];
 f.name='caller';f.params=['int'];
 doc.functions.push({name:'main',ret:'int',entry:'b0',params:[],blocks:[block('b0',[c(0,0)],{op:'return',value:0})]});
 const ops=[arg(0,0),c(1,0),{id:2,type:'bool',op,left:0,right:1}];
 const callOps=bound==='argument'?[call(3,0)]:[c(3,-1),call(4,3)];
 const callBlock=block(taken?'b1':'b2',callOps,{op:'return',value:callOps.at(-1).id});
 const other=block(taken?'b2':'b1',[],{op:'return',value:1});
 f.blocks=[block('b0',ops,{op:'branch',condition:2,yes:{target:'b1',args:[]},no:{target:'b2',args:[]}}),callBlock,other];
 return doc;
}
for(const [op,taken,bound,reach,negative] of [
 ['GreaterThanOrEqualI64',true,'argument','sat','unsat'],
 ['LessThanI64',false,'argument','sat','unsat'],
 ['LessThanI64',true,'argument','sat','sat'],
 ['GreaterThanOrEqualI64',false,'argument','sat','sat'],
 ['GreaterThanI64',true,'negative','sat','sat'],
 ['EqualI64',true,'argument','sat','unsat'],
 ['NotEqualI64',false,'argument','sat','unsat'],
]){
 const m=buildLoopCallerSmt(guarded(op,taken,bound),'caller');
 assert.equal(m.branch.taken,taken);
 const p=spawnSync(process.argv[2],['-in','-smt2'],{input:m.script,encoding:'utf8',timeout:30000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.status,0,p.stderr);assert.equal(p.stderr,'');assert.equal(p.signal,null);
 assert.equal(p.stdout,'reachable\n'+reach+'\nnegative\n'+negative+'\n');
 const r=classifyLoopCallerSmt(m,p.stdout);
 assert.equal(r.status,negative==='sat'?'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE':'MODEL_PRECONDITION_PROVED_ONLY');
 assert.equal(r.check_elision,false);
}
for(const [op,taken] of [['GreaterThanOrEqualI64',true],['LessThanI64',false]]){
 const doc=guarded(op,taken),f=doc.functions[1],other=f.blocks[2];
 other.ops=[call(4,0)];other.term.value=4;
 assert.throws(()=>buildLoopCallerSmt(doc,'caller'),/unique loop call arm/);
}
const unknown=buildLoopCallerSmt(guarded('GreaterThanI64',true),'caller');
assert.equal(classifyLoopCallerSmt(unknown,'reachable\nsat\nnegative\nunknown\n').status,'UNKNOWN');
console.log('LOOP_GUARDED_CALLER_SMT models=7 queries=14 rejection_controls=2 unknown_controls=1 MODEL_ONLY');
