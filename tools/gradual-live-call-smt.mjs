// Actual compiler CFG -> bounded call expansion -> actual SMT solver.
// Model-only evidence; no code generation authority.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {buildCallSmt,classifyCallSmt} from '../formal/gradual_call_smt.mjs';
const hash=b=>createHash('sha256').update(b).digest('hex');
const cases=[
 ['add','a + b','40, 2','7a5e699f38ea0d8b0d29636d203ae9390d818063fc590c8ce3adcb4a702b8570'],
 ['subtract','a - b','44, 2','2a3750957741f172e60a9318691a379850b061d39d92fb5a044350625a662e8f'],
 ['multiply','a * b','6, 7','daf102366f2bf8241498ee05ccf819c4cb6cda446996df0871321619fddd55d0'],
 ['intermediate','(a + b) - b','9223372036854775807, 1','7f1d18d4959efef754424d1884e81a3483a77938a0d5a37b5ea402e49582a0d9']
];
let producers,z3;
if(process.argv[2]==='--producer'){
 const [producer,solver,exe,...prefix]=process.argv.slice(3);
 assert.ok(['atto-source.llvm','atto-source.cranelift','atto-source.forge','atto-source.net','atto-source.java'].includes(producer),'unknown producer');
 assert.ok(solver&&exe);
 z3=fs.realpathSync(solver);
 producers=[[producer,fs.realpathSync(exe),prefix]];
}else{
 assert.equal(process.argv.length,5,'usage: node tools/gradual-live-call-smt.mjs /attoc /oreslang-jsc.mjs /z3 OR --producer LABEL /z3 /compiler [prefix...]');
 const [rust,js,solver]=process.argv.slice(2).map(p=>fs.realpathSync(p));
 z3=solver;
 producers=[['atto-source.rs',rust,[]],['atto-source.js',process.execPath,[js]]];
}
function run(exe,args,input){
 const p=spawnSync(exe,args,{input,timeout:30000,maxBuffer:1048576});
 if(p.error)throw p.error;
 assert.equal(p.status,0,String(p.stderr).slice(0,2000));assert.equal(p.signal,null);
 assert.equal(p.stderr.length,0);return p.stdout;
}
console.log(run(z3,['-version']).toString().trim());
const root=fs.mkdtempSync(path.join(os.tmpdir(),'atto-call-model-'));
let safe=0,possible=0,unreachable=0,queries=0;
try{
 for(const [name,expr,args,pin] of cases){
  const source=Buffer.from('fnc calculate(int a, int b): int { return '+expr+'; }\n'+'pub fnc main(): int { return calculate('+args+'); }\n');
  assert.equal(hash(source),pin);
  const src=path.join(root,name+'.atto'),unit='src/'+name+'.atto';
  fs.writeFileSync(src,source,{flag:'wx'});
  const results=[];
  for(const [producer,exe,prefix] of producers){
   const cli=[...prefix,'--index-cfg-v1',src,unit];
   const raw=run(exe,cli);
   assert.ok(raw.equals(run(exe,cli)));
   const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
   assert.equal(doc.producer,producer);assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,pin);
   const model=buildCallSmt(doc,'main');
   assert.equal(model.calls,2);
   const out=run(z3,['-in','-smt2'],model.script).toString();
   const report=classifyCallSmt(model,out);
   assert.equal(report.check_elision,false);
   const expected=name==='intermediate'?['model_counterexample_possible','unreachable_normal_path']:['model_safe'];
   assert.deepEqual(report.obligations.map(o=>o.result),expected);
   assert.deepEqual(report.obligations.map(o=>[o.reachability,o.overflow]),name==='intermediate'?[['sat','sat'],['unsat','unsat']]:[['sat','unsat']]);
   assert.equal(report.normal_return,name==='intermediate'?'unsat':'sat');
   for(const bad of [out.slice(0,-1),out+'sat\n',out.replace('q0','q999')])assert.throws(()=>classifyCallSmt(model,bad));
   const unconstrained=buildCallSmt(doc,'calculate');
   const unconstrainedReport=classifyCallSmt(unconstrained,run(z3,['-in','-smt2'],unconstrained.script).toString());
   assert.equal(unconstrainedReport.obligations[0].result,'model_counterexample_possible');
   assert.equal(unconstrainedReport.normal_return,'sat');
   safe+=report.obligations.filter(o=>o.result==='model_safe').length;
   possible+=report.obligations.filter(o=>o.result==='model_counterexample_possible').length;
   unreachable+=report.obligations.filter(o=>o.result==='unreachable_normal_path').length;
   queries+=model.queries.length+unconstrained.queries.length;
   results.push(report.obligations.map(o=>[o.result,o.reachability,o.overflow]));
   console.log(JSON.stringify({fixture:name,producer,source_sha256:pin,cfg_sha256:hash(raw),model_sha256:hash(model.script),transcript_sha256:hash(out),report,unconstrained:unconstrainedReport}));
  }
  for(const result of results.slice(1))assert.deepEqual(results[0],result);
  assert.ok(fs.readFileSync(src).equals(source));
 }
 assert.deepEqual([safe,possible,unreachable,queries],[3,1,1,28].map(n=>n*producers.length));
 console.log('LIVE_CALL_SMT_EXECUTED producers='+producers.length+' fixtures=4 queries='+queries+' safe='+safe+' overflow_possible='+possible+' unreachable='+unreachable+' MODEL_ONLY');
}finally{fs.rmSync(root,{recursive:true,force:true});}
