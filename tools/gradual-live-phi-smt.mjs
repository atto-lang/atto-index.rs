// Actual compiler CFG path analysis; model only, no check-elision authority.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {buildPathSmt,classifyPathSmt} from '../formal/gradual_path_smt.mjs';
const [producer,solver,compiler,...prefix]=process.argv.slice(2);
assert.ok(['atto-source.java','atto-source.cranelift'].includes(producer)&&solver&&compiler);
const hash=b=>createHash('sha256').update(b).digest('hex');
function run(exe,args,input){
 const p=spawnSync(exe,args,{input,timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;
 assert.equal(p.status,0,String(p.stderr));assert.equal(p.signal,null);assert.equal(p.stderr.length,0);
 return p.stdout;
}
const cases=[
 ['positive','41','x',['model_safe','model_counterexample_possible'],['sat','sat']],
 ['maximal','41','9223372036854775807',['model_safe','model_counterexample_possible'],['sat','unsat']],
 ['reversed','9223372036854775807','41',['model_counterexample_possible','model_safe'],['unsat','sat']]
];
const root=fs.mkdtempSync(path.join(os.tmpdir(),'atto-live-phi-'));
let count=0;
try{
 for(const [name,yes,no,expected,returns] of cases){
  const source=Buffer.from('fnc choose(bool flag, int x): int { return (if flag then '+yes+' else '+no+' fi) + 1; }\nfnc main(): int { return choose(true, 41); }\n');
  const unit='src/'+name+'.atto',file=path.join(root,name+'.atto');
  fs.writeFileSync(file,source,{flag:'wx'});
  const args=[...prefix,'--index-cfg-v1',file,unit],raw=run(compiler,args);
  assert.ok(raw.length>0&&raw.equals(run(compiler,args)));
  const d=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
  assert.equal(d.producer,producer);assert.equal(d.unit,unit);assert.equal(d.source_sha256,hash(source));
  assert.ok(d.functions.find(f=>f.name==='choose').blocks.some(b=>b.params.some(p=>p.type==='int')),'missing actual integer join');
  const m=buildPathSmt(d,'choose'),out=run(solver,['-in','-smt2'],m.script),r=classifyPathSmt(m,out.toString());
  assert.deepEqual(r.obligations.map(o=>o.result),expected);
  assert.deepEqual(r.normalReturns.map(o=>o.status),returns);
  assert.equal(r.check_elision,false);assert.equal(m.queries.length,6);
  assert.ok(fs.readFileSync(file).equals(source));
  count+=m.queries.length;
  console.log(JSON.stringify({fixture:name,producer,source_sha256:hash(source),cfg_sha256:hash(raw),model_sha256:hash(m.script),transcript_sha256:hash(out),results:r.obligations.map(o=>o.result),normal_returns:returns,check_elision:false}));
 }
 assert.equal(count,18);
 console.log('LIVE_PHI_SMT_EXECUTED producer='+producer+' fixtures=3 queries=18 MODEL_ONLY');
}finally{fs.rmSync(root,{recursive:true,force:true});}
