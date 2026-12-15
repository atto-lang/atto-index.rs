// Actual emitted CFG admission and conditional model analysis, no guest certification.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildAffineCallerSmt,classifyAffineCallerSmt} from '../formal/gradual_affine_loop_caller_smt.mjs';
const [producer,solver,compiler,...prefix]=process.argv.slice(2);
assert.ok(['atto-source.rs','atto-source.js','atto-source.java','atto-source.cranelift','atto-source.llvm','atto-source.forge','atto-source.net'].includes(producer)&&solver&&compiler);
const hash=b=>createHash('sha256').update(b).digest('hex');
function run(exe,args,input){
 const p=spawnSync(realpathSync(exe),args,{input,timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.status,0,String(p.stderr));assert.equal(p.signal,null);assert.equal(p.stderr.length,0);return p.stdout;
}
const loop='fnc accumulate(int n, int a): int { let int i = 0; let int s = a; while i < n { i = i + 1; s = s + 1; } return s; }\n';
const cases=[
 ['safe','return accumulate(2, 40);',['sat','unsat','unsat']],
 ['negative','return accumulate(0 - 1, 0);',['sat','sat','unsat']],
 ['overflow','return accumulate(1, 9223372036854775807);',['sat','unsat','sat']],
 ['guarded','if (x >= 0) { return accumulate(x, 0); } else { return 0; }',['sat','unsat','unsat']],
 ['complement','if (x < 0) { return 0; } else { return accumulate(x, 0); }',['sat','unsat','unsat']],
 ['unrelated_guard','if (x >= 0) { return accumulate(0 - 1, 0); } else { return 0; }',['sat','sat','unsat']],
 ['zero_trip_max','return accumulate(0, 9223372036854775807);',['sat','unsat','unsat']],
 ['guard_insufficient_sum','if (x >= 0) { return accumulate(x, 1); } else { return 0; }',['sat','unsat','sat']],
 ['upper_guard','if (x < 9223372036854775807) { return accumulate(1, x); } else { return 0; }',['sat','unsat','unsat']],
 ['prior_overflow','if (x >= 9223372036854775807) { return accumulate(x + 1, 0); } else { return 0; }',['unsat','unsat','unsat']]
];
const pins={
 safe:'1705f3b0da5d30a172c3988da7688110531f23bb0dbf029698d624f253c3489a',
 negative:'24e1b89f5c938b04b197c048c5e4314ca2c90021240eb689ca032be43cce3979',
 overflow:'eeb6e63de734ab72757f59a82e9682afcadf7695342db550e60139833b12c6b0',
 guarded:'1b0b20fc0c59ce78e568771ce3f14fc5396c2d676d9bfcb18c18a62e4cf26543',
 complement:'7a500d0323d4387c9af5820f01aa238d0619d474b37c7f90ba063b183039dcfe',
 unrelated_guard:'b101fa6c7b4d254d402c13051adae3843385c99d842f599a479fc74bce135ccc',
 zero_trip_max:'2a8c39efcaf3dfc22f848d1b83e16487583b728f26f5328fefa2bdead49afabf',
 guard_insufficient_sum:'a0cb9f59f76cf3fd3c003fbd9609b56e1f1a2504737c986a839d3e79dffab2fd',
 upper_guard:'ae869f439440d823eab8ce58d2c6334e37a9d10408f6e8b649c3a972f2f11222',
 prior_overflow:'f21c85be32a541e7ee9d918262c51ca07ff1abcc523c5b5f04c28666cf9a5220'
};
const root=mkdtempSync(join(tmpdir(),'atto-affine-caller-'));
let queries=0;
try{
 for(const [name,body,expected] of cases){
  const source=Buffer.from(loop+'fnc caller(int x): int { '+body+' }\npub fnc main(): int { return caller(2); }\n');
  assert.equal(hash(source),pins[name],'source fixture identity');
  const src=join(root,name+'.atto'),unit='src/'+name+'.atto';
  writeFileSync(src,source,{flag:'wx'});
  const args=[...prefix,'--index-cfg-v1',src,unit],raw=run(compiler,args);
  assert.ok(raw.length&&raw.equals(run(compiler,args)),'CFG replay mismatch');
  const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
  assert.equal(doc.producer,producer);assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,hash(source));
  const model=buildAffineCallerSmt(doc,'caller'),out=run(solver,['-in','-smt2'],model.script).toString();
  const transcript=['reachable',expected[0],'negative_bound',expected[1],'sum_out_of_range',expected[2]].join('\n')+'\n';
  assert.equal(out,transcript);
  const result=classifyAffineCallerSmt(model,out);
  assert.equal(result.status,expected[0]==='unsat'?'UNREACHABLE_NORMAL_CALL':expected.slice(1).every(v=>v==='unsat')?'MODEL_PRECONDITIONS_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE');
  assert.equal(result.check_elision,false);
  assert.deepEqual([result.reachability,result.negative_bound,result.sum_out_of_range],expected);
  for(const bad of [out.slice(0,-1),out+'sat\n','reachable\nunsat\nnegative_bound\nsat\nsum_out_of_range\nunsat\n'])assert.throws(()=>classifyAffineCallerSmt(model,bad));
  assert.ok(model.admission.preconditions.every(p=>p.status==='unproven'));
  assert.ok(readFileSync(src).equals(source));
  queries+=3;
  console.log(JSON.stringify({fixture:name,producer,source_sha256:hash(source),cfg_sha256:hash(raw),model_sha256:hash(model.script),transcript_sha256:hash(out),result}));
 }
 assert.equal(queries,30);
 console.log('LIVE_AFFINE_CALLER_SMT_EXECUTED producer='+producer+' fixtures=10 queries=30 MODEL_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
