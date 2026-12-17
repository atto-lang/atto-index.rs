// Forge native status ABI qualification; optional same-source checked CFG model, never certification.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {auditScalarCfg} from '../formal/gradual_scalar_audit.mjs';
const hash=b=>createHash('sha256').update(b).digest('hex');
const cases=[
 ['add','a + b','40, 2',42,0,'7a5e699f38ea0d8b0d29636d203ae9390d818063fc590c8ce3adcb4a702b8570'],
 ['subtract','a - b','44, 2',42,0,'2a3750957741f172e60a9318691a379850b061d39d92fb5a044350625a662e8f'],
 ['multiply','a * b','6, 7',42,0,'daf102366f2bf8241498ee05ccf819c4cb6cda446996df0871321619fddd55d0'],
 ['intermediate','(a + b) - b','9223372036854775807, 1',0,65537,'7f1d18d4959efef754424d1884e81a3483a77938a0d5a37b5ea402e49582a0d9']
];
const min=-(1n<<63n),max=(1n<<63n)-1n;
const points=[min,min+1n,-2n,-1n,0n,1n,2n,max-1n,max];
function expected(op,a,b){
 if(op==='/'&&b===0n)return [0n,65538];
 const v=op==='+'?a+b:op==='-'?a-b:op==='*'?a*b:a/b;
 return v<min||v>max?[0n,65537]:[v,0];
}
const literal=n=>n===min?'INT64_MIN':n<0n?'(-INT64_C('+(-n)+'))':'INT64_C('+n+')';
const prologue='#include <cstdint>\n#include <cassert>\n#include <cstddef>\nstruct Outcome { std::int64_t value; std::uint64_t tag, effect; };\nstatic_assert(sizeof(Outcome)==24 && offsetof(Outcome,effect)==16);\nextern "C" void oresforge_entry_effect(Outcome*,std::int64_t,std::int64_t,std::int64_t,std::int64_t);\n';
function row(a,b,v,status){
 return '  { '+literal(a)+', '+literal(b)+', '+literal(v)+', UINT64_C('+status+') },\n';
}
function driver(rows){
 return prologue+'struct Row {std::int64_t a,b,value; std::uint64_t effect;};\nstatic const Row rows[]={\n'+rows+'};\nint main(){for(const auto& r:rows){Outcome out{123,999,999};oresforge_entry_effect(&out,r.a,r.b,0,0);assert(out.effect==r.effect && out.tag==0 && out.value==r.value);}return 0;}\n';
}
function run(exe,args,timeout=30000){
 const p=spawnSync(exe,args,{timeout,maxBuffer:1048576});
 if(p.error)throw p.error;
 assert.equal(p.signal,null);
 assert.equal(p.status,0,String(p.stderr).slice(-3000));
 return p;
}
assert.ok(process.argv.length===4||(process.argv.length===5&&process.argv[4]==='--require-cfg'),'usage: node tools/gradual-scalar-forge-parity.mjs /absolute/oresforge /absolute/c++ [--require-cfg]');
const requireCfg=process.argv[4]==='--require-cfg';
const compiler=fs.realpathSync(process.argv[2]),cxx=fs.realpathSync(process.argv[3]);
const root=fs.mkdtempSync(path.join(os.tmpdir(),'atto-forge-live-'));
let counts=[0,0,0];
try{
 function execute(name,source,host,shared=false){
  const src=path.join(root,name+'.atto'),asm=path.join(root,name+'.s'),cpp=path.join(root,name+'.cpp');
  fs.writeFileSync(src,source,{flag:'wx'});
  let cfgEvidence;
  if(requireCfg&&shared){
   const unit='src/'+name+'.atto';
   const p=run(compiler,['--index-cfg-v1',src,unit]);
   assert.equal(p.stderr.length,0);
   assert.ok(p.stdout.length>0&&p.stdout.length<=1048576);
   assert.ok(p.stdout.equals(run(compiler,['--index-cfg-v1',src,unit]).stdout));
   const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(p.stdout));
   assert.equal(doc.producer,'atto-source.forge');assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,hash(source));
   const report=auditScalarCfg(doc,'calculate');
   const op={add:'CheckedAdd',subtract:'CheckedSubtract',multiply:'CheckedMultiply',intermediate:'CheckedAdd'}[name];
   const row=(value,opcode,left,right)=>({block:'b0',value,op:opcode,left,right,result:'unknown',disposition:'no_change_requested'});
   assert.equal(report.coverage,'scalar_arithmetic_model_only');
   assert.deepEqual(report.obligations,name==='intermediate'?[row(2,op,0,1),row(3,'CheckedSubtract',2,1)]:[row(2,op,0,1)]);
   cfgEvidence={cfg_sha256:hash(p.stdout),model:report};
  }
  const emit=()=>{const p=run(compiler,['emit-call-asm','x86_64',src]);assert.equal(p.stderr.length,0);return p.stdout;};
  const raw=emit();
  assert.ok(raw.length>0&&raw.length<=1048576&&raw.equals(emit()),'assembly replay mismatch');
  fs.writeFileSync(asm,raw,{flag:'wx'});fs.writeFileSync(cpp,host,{flag:'wx'});
  const native=[];
  // O0/O2 apply to the C++ caller, not Forge's emitted assembly.
  for(const opt of ['-O0','-O2']){
   const binary=path.join(root,name+opt);
   run(cxx,['-std=c++20','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',opt,asm,cpp,'-o',binary]);
   const exe=fs.readFileSync(binary);
   assert.ok(exe.length>0&&exe.length<=134217728&&exe.subarray(0,4).equals(Buffer.from([127,69,76,70])));
   const guest=run(binary,[]);assert.equal(guest.stdout.length,0);assert.equal(guest.stderr.length,0);
   native.push({caller_optimization:opt,guest_sha256:hash(exe)});
  }
  assert.ok(fs.readFileSync(src).equals(source));
  return {fixture:name,source_sha256:hash(source),asm_sha256:hash(raw),native,...(cfgEvidence?{cfg:cfgEvidence}:{})};
 }
 for(const [name,expr,args,value,status,pin] of cases){
  const source=Buffer.from('fnc calculate(int a, int b): int { return '+expr+'; }\n'+'pub fnc main(): int { return calculate('+args+'); }\n');
  assert.equal(hash(source),pin);
  console.log(JSON.stringify({...execute(name,source,driver(row(0n,0n,BigInt(value),status)),true),status,value,check_elision:false}));
 }
 for(const [name,op] of [['add','+'],['subtract','-'],['multiply','*'],['divide','/']]){
  let rows='';
  for(const a of points)for(const b of points){
   const [v,status]=expected(op,a,b);counts[status===0?0:status===65537?1:2]++;
   rows+=row(a,b,v,status);
  }
  const source=Buffer.from('pub fnc main(int a, int b): int { return a '+op+' b; }\n');
  console.log(JSON.stringify({...execute('boundary-'+name,source,driver(rows)),cases:81,check_elision:false}));
 }
 assert.deepEqual(counts,[240,75,9]);
 if(requireCfg)console.log('LIVE_FORGE_CFG_EXECUTED shared_fixtures=4 independent_cfg_models=4');
 console.log('LIVE_FORGE_EXECUTED shared_fixtures=4 shared_native=8 boundary_cases=324 boundary_calls=648 success=240 overflow=75 zero=9');
}finally{fs.rmSync(root,{recursive:true,force:true});}
