import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildUnitLoopSmt,classifyUnitLoopSmt} from '../formal/gradual_unit_loop_smt.mjs';
const [solver,rust]=process.argv.slice(2);
assert.ok(solver,'usage: node test SOLVER [ATTOC]');
const run=(exe,args,input)=>{const p=spawnSync(exe,args,{input,encoding:'utf8',timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.status,0,p.stderr);assert.equal(p.signal,null);assert.equal(p.stderr,'');return p.stdout;};
const c=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const jump=(target,args)=>({op:'jump',edge:{target,args}});
const block=(id,ops,term,params=[])=>({id,params,ops,term});
function fixture(n,op='NotEqualI64'){
 return {schema:'atto-index-scalar-cfg-v1',producer:'synthetic',unit:'loop.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',
 functions:[{name:'main',ret:'int',entry:'b0',params:[],blocks:[
  block('b0',[c(0,0)],jump('b1',[0])),
  block('b1',[c(2,n),{id:3,type:'bool',op,left:1,right:2}],{op:'branch',condition:3,yes:{target:'b2',args:[]},no:{target:'b3',args:[]}},[{id:1,type:'int'}]),
  block('b2',[c(4,1),{id:5,type:'int',op:'CheckedAdd',left:1,right:4}],jump('b1',[5])),
  block('b3',[],{op:'return',value:1})
 ]}]};
}
function check(doc){
 const model=buildUnitLoopSmt(doc),out=run(solver,['-in','-smt2'],model.script);
 assert.equal(classifyUnitLoopSmt(model,out).status,'MODEL_INDUCTION_PROVED_ONLY');
 for(const bad of [out.slice(0,-1),out+'sat\n',out.replace('unsat','unknown')])assert.throws(()=>classifyUnitLoopSmt(model,bad));
}
for(const n of [0n,1n,10n,9223372036854775807n])for(const op of ['NotEqualI64','LessThanI64'])check(fixture(n,op));
const mutations=[
 d=>d.functions[0].blocks[0].ops[0].integer='1',
 d=>d.functions[0].blocks[1].ops[0].integer='-1',
 d=>d.functions[0].blocks[1].ops[1].op='LessThanOrEqualI64',
 d=>d.functions[0].blocks[2].ops[0].integer='2',
 d=>d.functions[0].blocks[2].term.edge.args=[1],
 d=>d.functions[0].blocks[3].term.value=2,
];
for(const mutate of mutations){const d=fixture(10);mutate(d);assert.throws(()=>buildUnitLoopSmt(d));}
console.log('UNIT_LOOP_SYNTHETIC models=8 queries=72 structural_mutants=6 transcript_mutants=24 MODEL_ONLY');
if(rust){
 const root=mkdtempSync(join(tmpdir(),'atto-unit-loop-'));
 try{
  for(const n of [0,10]){
   const source='fnc main(): int { let int i = 0; while i != '+n+' { i = i + 1; } return i; }';
   const file=join(root,'loop'+n+'.atto'),unit='src/loop'+n+'.atto';
   writeFileSync(file,source,{flag:'wx'});
   const raw=run(realpathSync(rust),['--index-cfg-v1',file,unit]),d=JSON.parse(raw);
   assert.equal(d.producer,'atto-source.rs');assert.equal(d.unit,unit);
   assert.equal(d.source_sha256,createHash('sha256').update(source).digest('hex'));
   check(d);assert.equal(buildUnitLoopSmt(d).limit,String(n));
   console.log('UNIT_LOOP_COMPILER_CFG limit='+n+' source_sha256='+d.source_sha256+' cfg_sha256='+createHash('sha256').update(raw).digest('hex'));
  }
  console.log('UNIT_LOOP_COMPILER_EXECUTED models=2 queries=18 MODEL_ONLY');
 }finally{rmSync(root,{recursive:true,force:true});}
}
