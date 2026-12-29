// Same-byte extension of the live four-backend profile; separate .NET lane.
// Explicit structured NativeAOT path; no managed or JIT fallback.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {auditScalarCfg} from '../formal/gradual_scalar_audit.mjs';
const hash=b=>createHash('sha256').update(b).digest('hex');
const cases=[
 ['add','a + b','40, 2','CheckedAdd','7a5e699f38ea0d8b0d29636d203ae9390d818063fc590c8ce3adcb4a702b8570'],
 ['subtract','a - b','44, 2','CheckedSubtract','2a3750957741f172e60a9318691a379850b061d39d92fb5a044350625a662e8f'],
 ['multiply','a * b','6, 7','CheckedMultiply','daf102366f2bf8241498ee05ccf819c4cb6cda446996df0871321619fddd55d0'],
 ['intermediate','(a + b) - b','9223372036854775807, 1','CheckedAdd','7f1d18d4959efef754424d1884e81a3483a77938a0d5a37b5ea402e49582a0d9']
];
function run(cwd,exe,args,timeout=30000,maxBuffer=1048576){
 const p=spawnSync(exe,args,{cwd,timeout,maxBuffer});
 if(p.error)throw p.error;
 assert.equal(p.signal,null);
 return p;
}
function ok(p){assert.equal(p.status,0,String(p.stderr).slice(-3000));return p.stdout;}
function bytes(file,cap=1048576){
 const s=fs.statSync(file);assert.ok(s.isFile()&&s.size>0&&s.size<=cap);
 const b=fs.readFileSync(file);assert.ok(b.length>0&&b.length<=cap);return b;
}
assert.equal(process.argv.length,3,'usage: node tools/gradual-scalar-net-parity.mjs /absolute/pinned-net-tree');
const repo=fs.realpathSync(process.argv[2]), root=fs.mkdtempSync(path.join(os.tmpdir(),'atto-net-live-'));
const receipts=[];
try{
 for(const [name,expr,args,opcode,pin] of cases){
  const source=Buffer.from('fnc calculate(int a, int b): int { return '+expr+'; }\n'+'pub fnc main(): int { return calculate('+args+'); }\n');
  assert.equal(hash(source),pin,'quad fixture source mismatch');
  const src=path.join(root,name+'.atto'),unit='src/'+name+'.atto';
  fs.writeFileSync(src,source,{flag:'wx'});
  const out='artifacts/gradual-live-'+name;
  // Existing release script verifies ELF architecture and no managed sidecars.
  const build=run(repo,'bash',['scripts/publish-linux.sh',src,out,'--structured'],900000,16777216);
  if(build.status!==0){process.stderr.write(build.stdout);process.stderr.write(build.stderr);}
  const log=ok(build).toString();
  assert.ok(log.includes('LINUX_NET_NATIVE_AOT_COMPILER_AND_APP_PUBLISHED'));
  const compiler=path.join(repo,'artifacts/compiler/linux-x64/oresnet');
  const app=path.join(repo,out,'linux-x64/oreslang-app');
  const cil=path.join(repo,'artifacts/generated/linux-x64/OresGenerated.dll');
  const cfgRun=()=>ok(run(repo,compiler,['--index-cfg-v1',src,unit]));
  const raw=cfgRun();assert.ok(raw.length>0&&raw.length<=1048576&&raw.equals(cfgRun()),'CFG replay mismatch');
  const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
  assert.equal(doc.producer,'atto-source.net');
  assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,pin);
  const analysis=auditScalarCfg(doc,'calculate');
  assert.equal(analysis.coverage,'scalar_arithmetic_model_only');
  const overflow=name==='intermediate';
  assert.deepEqual(analysis.obligations.map(o=>[o.op,o.result,o.disposition]),
    (overflow?[opcode,'CheckedSubtract']:[opcode]).map(op=>[op,'unknown','no_change_requested']));
  const fn=doc.functions.find(f=>f.name==='calculate');
  const defs=new Map(fn.blocks.flatMap(b=>b.ops.map(o=>[o.id,o])));
  const first=analysis.obligations[0],last=analysis.obligations.at(-1);
  assert.equal(defs.get(first.left).op,'Argument');assert.equal(defs.get(first.left).integer,'0');
  assert.equal(defs.get(first.right).op,'Argument');assert.equal(defs.get(first.right).integer,'1');
  if(overflow){assert.equal(last.left,first.value);assert.equal(last.right,first.right);}
  const block=fn.blocks.find(b=>b.id===last.block);
  assert.equal(block.term.op,'return');assert.equal(block.term.value,last.value);
  const exe=bytes(app,134217728);assert.ok(exe.subarray(0,4).equals(Buffer.from([127,69,76,70])));
  const result=run(repo,app,[]);
  if(overflow){
    assert.equal(result.status,70);
    assert.equal(result.stdout.length,0);
    assert.equal(result.stderr.toString().trim(),'Oreslang arithmetic overflow');
  }else{
    assert.equal(result.status,0);assert.equal(result.stderr.length,0);
    assert.equal(result.stdout.toString().trim(),'42');
  }
  assert.ok(fs.readFileSync(src).equals(source),'source changed');
  assert.ok(fs.readFileSync(app).equals(exe),'guest changed');
  const receipt={fixture:name,source_sha256:pin,producer:doc.producer,raw_cfg_sha256:hash(raw),
    compiler_sha256:hash(bytes(compiler,134217728)),cil_sha256:hash(bytes(cil,16777216)),
    guest_sha256:hash(exe),analysis,guest_result:overflow?'overflow':42,check_elision:false};
  receipts.push(receipt);console.log(JSON.stringify(receipt));
 }
 assert.equal(receipts.length,4);
 console.log('LIVE_NET_EXECUTED fixtures=4 native_guests=4 independent_cfg_models=4');
}finally{fs.rmSync(root,{recursive:true,force:true});}
