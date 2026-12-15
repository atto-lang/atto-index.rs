// Actual emitted CFG admission and conditional model analysis, no guest certification.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildNestedCallerSmt,classifyNestedCallerSmt} from '../formal/gradual_nested_loop_caller_smt.mjs';
const [producer,solver,compiler,...prefix]=process.argv.slice(2);
assert.ok(['atto-source.rs','atto-source.js','atto-source.java','atto-source.cranelift','atto-source.llvm','atto-source.forge','atto-source.net'].includes(producer)&&solver&&compiler);
const hash=b=>createHash('sha256').update(b).digest('hex');
function run(exe,args,input){
 const p=spawnSync(realpathSync(exe),args,{input,timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.status,0,String(p.stderr));assert.equal(p.signal,null);assert.equal(p.stderr.length,0);return p.stdout;
}
const loop='fnc nested(int n, int m): int { let int i = 0; while i < n { let int j = 0; while j < m { j = j + 1; } i = i + 1; } return i; }\n';
const cases=[
 ['safe','return nested(2, 3);',['sat','unsat','unsat']],
 ['zero_max','return nested(0, 9223372036854775807);',['sat','unsat','unsat']],
 ['negative_outer','return nested(0 - 1, 3);',['sat','sat','unsat']],
 ['negative_inner','return nested(3, 0 - 1);',['sat','unsat','sat']],
 ['positive_guard','if (x >= 0) { return nested(x, 0); } else { return 0; }',['sat','unsat','unsat']],
 ['complement_guard','if (x < 0) { return 0; } else { return nested(0, x); }',['sat','unsat','unsat']],
 ['shared_bound_guard','if (x >= 0) { return nested(x, x); } else { return 0; }',['sat','unsat','unsat']],
 ['prior_overflow','if (x >= 9223372036854775807) { return nested(x + 1, 0); } else { return 0; }',['unsat','unsat','unsat']]
];
const pins={
 safe:'db17161faf31207734ed19a9efdcbce4ae37862165e3ecdc4a1270513766c859',
 zero_max:'2d113ae6ae3dd9678f1e9ef933d581d9f52676b013a8b017c020c33562737b45',
 negative_outer:'d5ef0db90a61c71a5404baf5b552342c24d7e5a542ff702b19a5416fd33691ac',
 negative_inner:'c4e84eef2a5f4b397c81ba2149459e9b719c0bd8adc8546564285425484f1177',
 positive_guard:'4aa0b4af6a57d62a04430b3feaec601294387a598c0f182d32a169f58ea901e4',
 complement_guard:'cdf94d75d51887815e8d69938db5bf29cd4af85fccc79e088c6217bc720c2e31',
 shared_bound_guard:'66cb6df8710c73f7e853464e1796a0d8d26993f90e8a4179ed96ce7155d52530',
 prior_overflow:'2293340ad8da17adbdc0d3430272504f1f592b5899f1bfc78ffa9bae53d961fa'
};
const root=mkdtempSync(join(tmpdir(),'atto-nested-caller-'));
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
  const model=buildNestedCallerSmt(doc,'caller'),out=run(solver,['-in','-smt2'],model.script).toString();
  const transcript=['reachable',expected[0],'negative_outer',expected[1],'negative_inner',expected[2]].join('\n')+'\n';
  assert.equal(out,transcript);
  const result=classifyNestedCallerSmt(model,out);
  assert.equal(result.status,expected[0]==='unsat'?'UNREACHABLE_NORMAL_CALL':expected.slice(1).every(v=>v==='unsat')?'MODEL_PRECONDITIONS_PROVED_ONLY':'MODEL_PRECONDITION_COUNTEREXAMPLE_POSSIBLE');
  assert.equal(result.check_elision,false);
  assert.deepEqual([result.reachability,result.negative_outer,result.negative_inner],expected);
  for(const bad of [out.slice(0,-1),out+'sat\n','reachable\nunsat\nnegative_outer\nsat\nnegative_inner\nunsat\n'])assert.throws(()=>classifyNestedCallerSmt(model,bad));
  assert.ok(model.admission.preconditions.every(p=>p.status==='unproven'));
  assert.ok(readFileSync(src).equals(source));
  queries+=3;
  console.log(JSON.stringify({fixture:name,producer,source_sha256:hash(source),cfg_sha256:hash(raw),model_sha256:hash(model.script),transcript_sha256:hash(out),result}));
 }
 assert.equal(queries,24);
 console.log('LIVE_NESTED_CALLER_SMT_EXECUTED producer='+producer+' fixtures=8 queries=24 MODEL_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
