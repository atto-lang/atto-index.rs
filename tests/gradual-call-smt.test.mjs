import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildCallSmt,classifyCallSmt} from '../formal/gradual_call_smt.mjs';
const [solver,rust,js]=process.argv.slice(2);
assert.ok(solver&&((!rust&&!js)||(rust&&js)),'usage: test SOLVER [ATToc JS]');
const sha=b=>createHash('sha256').update(b).digest('hex');
const run=(exe,args,input)=>{const p=spawnSync(exe,args,{input,encoding:'utf8',timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.signal,null);assert.equal(p.status,0,p.stderr);assert.equal(p.stderr,'');return p.stdout;};
const doc=functions=>({schema:'atto-index-scalar-cfg-v1',scope:'normal-flow-scalar-ssa',producer:'synthetic-model',unit:'test.atto',source_sha256:'0'.repeat(64),functions});
const fn=(name,params,ops,value)=>({name,ret:'int',params,entry:'b0',blocks:[{id:'b0',params:[],ops,term:{op:'return',value}}]});
const arg=(id,n)=>({id,type:'int',op:'Argument',integer:String(n)});
const c=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const op=(id,opcode,left,right)=>({id,type:'int',op:opcode,left,right});
const call=(id,target,args)=>({id,type:'int',op:'Call',target,args});
const calc=(opcode)=>fn('calculate',['int','int'],[arg(0,0),arg(1,1),op(2,opcode,0,1)],2);
const solve=(model)=>classifyCallSmt(model,run(solver,['-in','-smt2'],model.script));
const cases=[
 ['add','a + b','40, 2','CheckedAdd',false],
 ['subtract','a - b','44, 2','CheckedSubtract',false],
 ['multiply','a * b','6, 7','CheckedMultiply',false],
 ['intermediate','(a + b) - b','9223372036854775807, 1','CheckedAdd',true],
];
const check=(report,overflow)=>{assert.equal(report.check_elision,false);
 assert.deepEqual(report.obligations.map(x=>x.result),overflow?['model_counterexample_possible','unreachable_normal_path']:['model_safe']);
 assert.equal(report.normal_return,overflow?'unsat':'sat');};
for(const [name,expr,values,opcode,overflow] of cases){
 const f=calc(opcode);
 if(overflow){f.blocks[0].ops.push(op(3,'CheckedSubtract',2,1));f.blocks[0].term.value=3;}
 const [a,b]=values.split(', ');
 const d=doc([f,fn('main',[],[c(0,a),c(1,b),call(2,'calculate',[0,1])],2)]);
 const m=buildCallSmt(d);check(solve(m),overflow);
 assert.throws(()=>classifyCallSmt(m,'q0\nsat\n'),/inventory/);
 assert.throws(()=>classifyCallSmt(m,'forged\n'+('sat\nq1\n').repeat(m.queries.length)),/inventory|order/);
}
const repeated=doc([calc('CheckedAdd'),fn('main',[],[c(0,1),c(1,2),c(2,'9223372036854775807'),call(3,'calculate',[0,1]),call(4,'calculate',[2,0])],4)]);
const rep=solve(buildCallSmt(repeated));
assert.deepEqual(rep.obligations.map(x=>x.result),['model_safe','model_counterexample_possible']);
assert.notEqual(rep.obligations[0].context,rep.obligations[1].context);
// A later straight-line query only adds constraints to its predecessor.
const transcriptModel=buildCallSmt(repeated);
const transcript=statuses=>transcriptModel.queries.flatMap((q,i)=>[q.label,statuses[i]]).join('\n')+'\n';
for(const statuses of [
 ['unsat','sat','unsat','unsat','unsat'],
 ['unsat','unsat','sat','unsat','unsat'],
 ['unsat','unsat','unknown','sat','unsat'],
 ['unsat','unsat','unsat','unsat','sat'],
])assert.throws(()=>classifyCallSmt(transcriptModel,transcript(statuses)),/inconsistent call transcript/);
for(const statuses of [
 ['sat','unsat','sat','sat','unsat'],
 ['unsat','unknown','unknown','unknown','unknown'],
 ['unknown','unknown','sat','unsat','sat'],
])assert.equal(classifyCallSmt(transcriptModel,transcript(statuses)).check_elision,false);
console.log('CALL_SMT_TRANSCRIPT_CONSISTENCY rejected=4 conservative_controls=3');
const dynamic=solve(buildCallSmt(repeated,'calculate'));
assert.equal(dynamic.obligations[0].result,'model_counterexample_possible');
assert.equal(dynamic.normal_return,'sat');
const recursive=doc([fn('main',[],[call(0,'main',[])],0)]);
assert.throws(()=>buildCallSmt(recursive),/recursive/);
const div=doc([calc('CheckedDivide'),fn('main',[],[c(0,4),c(1,2),call(2,'calculate',[0,1])],2)]);
assert.throws(()=>buildCallSmt(div),/unsupported/);
const malformed=structuredClone(repeated);malformed.functions[1].blocks[0].ops[3].args[0]=99;
assert.throws(()=>buildCallSmt(malformed),/SSA/);
console.log('CALL_SMT_SYNTHETIC_EXECUTED cases=9 model_only=true');
if(rust&&js){
 const root=mkdtempSync(join(tmpdir(),'atto-call-smt-'));
 try{
  for(const [name,expr,values,opcode,overflow] of cases){
   const source='fnc calculate(int a, int b): int { return '+expr+'; }\npub fnc main(): int { return calculate('+values+'); }\n';
   const file=join(root,name+'.atto'),unit='src/'+name+'.atto';writeFileSync(file,source,{flag:'wx'});
   for(const [producer,exe,prefix] of [['atto-source.rs',realpathSync(rust),[]],['atto-source.js',process.execPath,[realpathSync(js)]]]){
    const raw=run(exe,[...prefix,'--index-cfg-v1',file,unit]);
    const d=JSON.parse(raw);assert.equal(d.source_sha256,sha(source));assert.equal(d.producer,producer);assert.equal(d.unit,unit);
    check(solve(buildCallSmt(d)),overflow);
    console.log('CALL_SMT_COMPILER_CFG producer='+producer+' fixture='+name+' source_sha256='+sha(source)+' cfg_sha256='+sha(raw));
   }
  }
  console.log('CALL_SMT_COMPILER_CFG_EXECUTED models=8 check_elision=false');
 }finally{rmSync(root,{recursive:true,force:true});}
}
