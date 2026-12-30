import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {admitSymbolicUnitLoop} from '../formal/gradual_unit_loop_smt.mjs';
const hash=x=>createHash('sha256').update(x).digest('hex');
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
for(const op of ['LessThanI64','NotEqualI64'])for(const reverse of [false,true]){
 const result=admitSymbolicUnitLoop(fixture(op,reverse),'loop');
 assert.equal(result.status,'CONDITIONAL_MODEL_CANDIDATE');
 assert.deepEqual(result.precondition,{argument_index:0,relation:'nonnegative_i64',status:'unproven'});
 assert.equal(result.bound,reverse?3:2);assert.equal(result.induction,reverse?2:3);assert.equal(result.check_elision,false);
}
const mutations=[
 d=>d.functions[0].blocks[0].term.edge.args=[0,0],
 d=>d.functions[0].blocks[1].ops[0].op='LessThanOrEqualI64',
 d=>d.functions[0].blocks[1].ops[0].right=3,
 d=>d.functions[0].blocks[2].ops[0].integer='2',
 d=>d.functions[0].blocks[2].term.edge.args=[6,6],
 d=>d.functions[0].blocks[2].term.edge.args=[2,3],
 d=>d.functions[0].blocks[3].term.value=2,
];
for(const mutate of mutations){const d=fixture('LessThanI64',false);mutate(d);assert.throws(()=>admitSymbolicUnitLoop(d,'loop'));}
const model=readFileSync(new URL('../formal/gradual_symbolic_loop.smt2',import.meta.url));
assert.equal(hash(model),'1d685bef30c6a50e7d3ffa37bc6698919920d062ea4e76c6b12f3b26d289224a');
const p=spawnSync(process.argv[2],['-in','-smt2'],{input:model,encoding:'utf8',timeout:45000,maxBuffer:1048576});
if(p.error)throw p.error;assert.equal(p.status,0,p.stderr);assert.equal(p.signal,null);assert.equal(p.stderr,'');
const labels=['P01 initialization','P02 strict and inequality guards equivalent','P03 increment representable','P04 backedge preserves invariant','P05 strict guard exit equals bound','P06 nonnegative decreasing rank','M01 negative bound invalidates initialization','M02 negative bound breaks strict exit identity','M03 negative bound permits inequality overflow','M04 nonstrict guard permits overflow','R01 zero-trip exit','R02 positive-bound first iteration','R03 maximal-bound last iteration'];
assert.equal(p.stdout,labels.flatMap((l,i)=>[l,i<6?'unsat':'sat']).join('\n')+'\n');
console.log('SYMBOLIC_LOOP_MODEL_EXECUTED queries=13 cfg_admission=4 cfg_rejections=7 precondition=unproven MODEL_ONLY');
