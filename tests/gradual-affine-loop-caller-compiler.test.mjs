// Actual emitted CFG admission and conditional model analysis, no guest certification.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildAffineCallerSmt,classifyAffineCallerSmt} from '../formal/gradual_affine_loop_caller_smt.mjs';
const [producer,solver,compiler,...prefix]=process.argv.slice(2);
assert.ok(['atto-source.rs','atto-source.js'].includes(producer)&&solver&&compiler);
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
 ['unrelated_guard','if (x >= 0) { return accumulate(0 - 1, 0); } else { return 0; }',['sat','sat','unsat']]
];
const root=mkdtempSync(join(tmpdir(),'atto-affine-caller-'));
let queries=0;
try{
 for(const [name,body,expected] of cases){
  const source=Buffer.from(loop+'fnc caller(int x): int { '+body+' }\npub fnc main(): int { return caller(2); }\n');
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
  assert.equal(result.status,expected.slice(1).every(v=>v==='unsat')?'MODEL_PRECONDITIONS_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE');
  assert.equal(result.check_elision,false);
  assert.ok(model.admission.preconditions.every(p=>p.status==='unproven'));
  assert.ok(readFileSync(src).equals(source));
  queries+=3;
  console.log(JSON.stringify({fixture:name,producer,source_sha256:hash(source),cfg_sha256:hash(raw),model_sha256:hash(model.script),transcript_sha256:hash(out),result}));
 }
 assert.equal(queries,18);
 console.log('LIVE_AFFINE_CALLER_SMT_EXECUTED producer='+producer+' fixtures=6 queries=18 MODEL_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
