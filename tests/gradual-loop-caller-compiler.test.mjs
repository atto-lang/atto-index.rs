// Real compiler CFG qualification, not guest execution or check-elision authority.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildLoopCallerSmt,classifyLoopCallerSmt} from '../formal/gradual_loop_caller_smt.mjs';
let producer='atto-source.rs', solver, compiler, prefix=[];
if(process.argv[2]==='--producer'){
 [producer,solver,compiler,...prefix]=process.argv.slice(3);
 assert.ok(['atto-source.java','atto-source.cranelift','atto-source.js','atto-source.llvm','atto-source.forge','atto-source.net'].includes(producer),'unsupported producer');
 assert.ok(solver&&compiler);
}else{
 assert.equal(process.argv.length,4);
 [solver,compiler]=process.argv.slice(2);
}
const sha=b=>createHash('sha256').update(b).digest('hex');
const run=(exe,args,input)=>{
 const p=spawnSync(exe,args,{input,timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;
 assert.equal(p.status,0,String(p.stderr));assert.equal(p.signal,null);assert.equal(p.stderr.length,0);
 return p.stdout;
};
// The pinned compiler accepts its existing assignment dialect in loop bodies.
const loop='fnc count_to(int n): int { let int i = 0; while i != n { i = i + 1; } return i; }\n';
const cases=[
 ['positive','n >= 0','return count_to(n);','return 0;',true,'unsat'],
 ['complement','n < 0','return 0;','return count_to(n);',false,'unsat'],
 ['negative','n < 0','return count_to(n);','return 0;',true,'sat'],
 ['wrong_bound','n > 0','return count_to(0 - 1);','return 0;',true,'sat'],
];
const pins={
 positive:'a52b78e0971f0e91ee2ed96e06df9af43dd1ce5ec6c90610a8da409148077b7e',
 complement:'24344b2d9cb16aaa909b5816e4234069936547c4211ffbe12342d4f6ecf4dce4',
 negative:'051d0543910323b4e964b0235a377d03c589b5ad39fa905418a5342c0e760e85',
 wrong_bound:'e8ff74859a7e433c09150d2288885ebf374ecbacd6f5f1dc05e9d06b88373dae'
};
const root=mkdtempSync(join(tmpdir(),'atto-guarded-loop-'));
try {
 for(const [name,guard,yes,no,taken,negative] of cases){
  const source=Buffer.from(loop+'fnc guarded(int n): int { if ('+guard+') { '+yes+' } else { '+no+' } }\n'+'pub fnc main(): int { return guarded(10); }\n');
  assert.equal(sha(source),pins[name]);
  const file=join(root,name+'.atto'),unit='src/'+name+'.atto';
  writeFileSync(file,source,{flag:'wx'});
  const cli=[...prefix,'--index-cfg-v1',file,unit];
  const raw=run(realpathSync(compiler),cli);
  assert.ok(raw.equals(run(realpathSync(compiler),cli)),'nondeterministic CFG');
  const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
  assert.equal(doc.producer,producer);assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,sha(source));
  const model=buildLoopCallerSmt(doc,'guarded','count_to');
  assert.equal(model.branch.taken,taken);
  assert.equal(model.admission.precondition.status,'unproven');
  const transcript=run(realpathSync(solver),['-in','-smt2'],model.script).toString();
  assert.equal(transcript,'reachable\nsat\nnegative\n'+negative+'\n');
  const result=classifyLoopCallerSmt(model,transcript);
  assert.equal(result.status,negative==='unsat'?'MODEL_PRECONDITION_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE');
  assert.equal(result.check_elision,false);
  assert.equal(result.reachability,'sat');
  assert.equal(result.negative,negative);
  for(const bad of [transcript.slice(0,-1),transcript+'sat\n','reachable\nunsat\nnegative\nsat\n'])assert.throws(()=>classifyLoopCallerSmt(model,bad));
  assert.ok(readFileSync(file).equals(source));
  console.log(JSON.stringify({fixture:name,producer:doc.producer,source_sha256:sha(source),cfg_sha256:sha(raw),model_sha256:sha(model.script),transcript_sha256:sha(transcript),result}));
 }
 console.log('GUARDED_LOOP_COMPILER_CFG_EXECUTED producers=1 fixtures=4 queries=8 MODEL_ONLY');
 console.log('GUARDED_LOOP_PRODUCER_EXECUTED producer='+producer+' fixtures=4 queries=8 MODEL_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
