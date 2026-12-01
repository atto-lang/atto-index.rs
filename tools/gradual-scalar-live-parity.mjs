#!/usr/bin/env node
// Local, explicitly supplied compiler installations only. No fetch, checkout,
// remote carrier, fake receipt, or substitution for an unavailable compiler.
import assert from 'node:assert/strict';
import {mkdtempSync,readFileSync,writeFileSync,statSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {fileURLToPath} from 'node:url';
import {auditScalarCfg} from '../formal/gradual_scalar_audit.mjs';

const MAX=1048576;
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const cli=fileURLToPath(new URL('./gradual-scalar-audit.mjs',import.meta.url));
const decode=raw=>JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
function readArtifact(path){
  const st=statSync(path);
  assert.ok(st.isFile()&&st.size<=MAX&&st.size>0,'artifact size/type');
  const raw=readFileSync(path);
  assert.ok(raw.length>0&&raw.length<=MAX,'artifact byte budget');
  return raw;
}
function run(exe,args){
  const p=spawnSync(exe,args,{encoding:null,timeout:30000,maxBuffer:MAX,windowsHide:true});
  if(p.error)throw p.error;
  assert.equal(p.status,0,`${exe}: ${String(p.stderr).slice(0,2000)}`);
  assert.equal(p.signal,null);
  assert.ok(p.stdout.length<=MAX,'stdout budget');
  return p.stdout;
}
function inspect(raw,source,unit,producer,opcode,overflow=false){
  const doc=decode(raw);
  assert.equal(doc.producer,producer);
  assert.equal(doc.unit,unit);
  assert.equal(doc.source_sha256,hash(source));
  const analysis=auditScalarCfg(doc,'calculate');
  assert.equal(analysis.coverage,'scalar_arithmetic_model_only');
  assert.equal(analysis.obligations.length,overflow?2:1);
  const row=analysis.obligations[0];
  assert.equal(row.op,opcode);
  assert.equal(row.result,'unknown'); // unconstrained parameter inputs
  assert.equal(row.disposition,'no_change_requested');
  const fn=doc.functions.find(f=>f.name==='calculate');
  const defs=new Map(fn.blocks.flatMap(b=>b.ops.map(o=>[o.id,o])));
  const left=defs.get(row.left),right=defs.get(row.right);
  assert.equal(left.op,'Argument');assert.equal(left.integer,'0');
  assert.equal(right.op,'Argument');assert.equal(right.integer,'1');
  if(overflow){
    const next=analysis.obligations[1];
    assert.equal(next.op,'CheckedSubtract');
    assert.equal(next.left,row.value);
    assert.equal(next.right,row.right);
    assert.equal(next.result,'unknown');
    assert.equal(next.disposition,'no_change_requested');
    const block=fn.blocks.find(b=>b.id===next.block);
    assert.ok(block&&block.term.op==='return'&&block.term.value===next.value);
  }
  return {producer,source_sha256:hash(source),raw_cfg_sha256:hash(raw),
    op:row.op,result:row.result,disposition:row.disposition};
}
const cases=[
  ['add','a + b','40, 2','CheckedAdd'],
  ['subtract','a - b','44, 2','CheckedSubtract'],
  ['multiply','a * b','6, 7','CheckedMultiply'],
  ['intermediate','(a + b) - b','9223372036854775807, 1','CheckedAdd',true],
];
try {
  assert.ok([4,6].includes(process.argv.length),'usage: node tools/gradual-scalar-live-parity.mjs /absolute/attoc /absolute/oreslang-jsc.mjs [/absolute/oreslang-llvmc /absolute/clang]');
  const rust=realpathSync(process.argv[2]),js=realpathSync(process.argv[3]);
  assert.ok(statSync(rust).isFile()&&statSync(js).isFile(),'local compiler paths required');
  const llvm=process.argv.length===6?realpathSync(process.argv[4]):null;
  const clang=llvm?realpathSync(process.argv[5]):null;
  if(llvm)assert.ok(statSync(llvm).isFile()&&statSync(clang).isFile(),'local LLVM compiler and linker paths required');
  const root=mkdtempSync(join(tmpdir(),'atto-live-cfg-'));
  try {
    const receipts=[];
    for(const [name,expression,args,op,overflow=false] of cases){
      const src=join(root,name+'.atto'),unit='src/'+name+'.atto';
      const source=Buffer.from('fnc calculate(int a, int b): int { return '+expression+'; }\n'+
        'pub fnc main(): int { return calculate('+args+'); }\n');
      writeFileSync(src,source,{flag:'wx'});
      const wasm=join(root,name+'.wasm'),esm=join(root,name+'.mjs');
      const cfgPath=join(root,name+'.cfg.json'),reportPath=join(root,name+'.report.json');
      const rustCfg=run(rust,['--index-cfg-v1',src,unit]);
      const rustReport=run(rust,['--verify-audit-scalar-v1',src,unit,'calculate']);
      run(rust,[src,'-o',wasm]);
      writeFileSync(cfgPath,rustCfg,{flag:'wx'});writeFileSync(reportPath,rustReport,{flag:'wx'});
      const comparison=decode(run(process.execPath,[cli,'--compare-rust',cfgPath,src,'calculate',reportPath,wasm]));
      assert.equal(comparison.status,'MODEL_AGREEMENT_ONLY');
      assert.equal(comparison.coverage,'scalar_arithmetic_model_only');
      assert.equal(comparison.obligations,overflow?2:1);
      const wasmBytes=readArtifact(wasm);
      assert.equal(comparison.guest_sha256,hash(wasmBytes));
      const rustFacts=inspect(rustCfg,source,unit,'atto-source.rs',op,overflow);
      const jsCfg=run(process.execPath,[js,'--index-cfg-v1',src,unit]);
      const jsFacts=inspect(jsCfg,source,unit,'atto-source.js',op,overflow);
      run(process.execPath,[js,'--atto-scalar-v1',src,'--out='+esm]);
      const esmBytes=readArtifact(esm);
      // Use separate bounded processes; executing a compiler's generated guest
      // is not part of the model comparison CLI itself.
      const wg=run(process.execPath,['--input-type=module','-e',
        'import fs from "node:fs";const {instance}=await WebAssembly.instantiate(fs.readFileSync(process.argv[1]),{});const want=process.argv[2];let r;try{r=instance.exports.main()}catch(e){if(want!=="overflow"||!(e instanceof WebAssembly.RuntimeError)||instance.exports.panic_code?.value!==1)throw e;console.log("overflow");process.exit(0)}if(want!=="42"||(r!==42&&r!==42n)||instance.exports.panic_code?.value!==0)process.exit(1);console.log("42")',wasm,overflow?'overflow':'42']);
      const jg=run(process.execPath,['--input-type=module','-e',
        'import {pathToFileURL} from "node:url";const m=await import(pathToFileURL(process.argv[1]).href);const want=process.argv[2];let r;try{r=m.main()}catch(e){if(want!=="overflow"||!String(e.message).includes("ORES_I64_OVERFLOW"))throw e;console.log("overflow");process.exit(0)}if(want!=="42"||r!==42n)process.exit(1);console.log("42")',esm,overflow?'overflow':'42']);
      const outcome=overflow?'overflow':42;
      assert.equal(wg.toString(),String(outcome)+'\n');assert.equal(jg.toString(),String(outcome)+'\n');
      assert.ok(readFileSync(src).equals(source),'source changed');
      const receipt={fixture:name,source_sha256:hash(source),rust:{...rustFacts,guest_sha256:hash(wasmBytes),model_agreement:comparison.status,guest_result:outcome},
        js:{...jsFacts,guest_sha256:hash(esmBytes),guest_result:outcome}};
      if(llvm){
        const llvmCfg=run(llvm,['--index-cfg-v1',src,unit]);
        const llvmFacts=inspect(llvmCfg,source,unit,'atto-source.llvm',op,overflow);
        const ir=run(llvm,[src]);
        assert.ok(ir.length>0,'missing LLVM IR');
        const ll=join(root,name+'.ll');
        writeFileSync(ll,ir,{flag:'wx'});
        const native=[];
        for(const opt of ['-O0','-O2']){
          const exe=join(root,name+opt);
          run(clang,[opt,ll,'-o',exe]);
          const bytes=readArtifact(exe);
          const result=spawnSync(exe,[],{timeout:30000,maxBuffer:MAX,windowsHide:true});
          if(result.error)throw result.error;
          if(overflow){
            assert.equal(result.status,null);
            assert.ok(['SIGILL','SIGTRAP'].includes(result.signal),'expected native llvm.trap signal');
          }else{
            assert.equal(result.signal,null);
            assert.equal(result.status,42);
            assert.equal(result.stderr.length,0);
          }
          assert.equal(result.stdout.length,0);
          native.push({optimization:opt,guest_sha256:hash(bytes),guest_result:outcome,...(overflow?{terminal_signal:result.signal}:{})});
        }
        receipt.llvm={...llvmFacts,ir_sha256:hash(ir),native};
      }
      assert.ok(readFileSync(src).equals(source),'source changed after all backends');
      receipts.push(receipt);
    }
    console.log(JSON.stringify({schema:'atto-gradual-local-parity-v1',status:'LOCAL_SELECTED_PROFILE_EXECUTED',
      evidence:'LOCAL_UNATTESTED',check_elision:false,fixtures:receipts}));
  } finally {rmSync(root,{recursive:true,force:true});}
} catch(e) {
  console.error('E_LIVE_SCALAR_PARITY: '+e.message);process.exitCode=1;
}
