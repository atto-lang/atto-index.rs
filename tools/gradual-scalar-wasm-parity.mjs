// Same-source LLVM-to-Wasm integration witness, NOT an independent compiler.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {summarizeOverflowIr} from './gradual-wasm-overflow-diagnostic.mjs';
const hash=b=>createHash('sha256').update(b).digest('hex');
const cases=[
 ['add','a + b','40, 2','7a5e699f38ea0d8b0d29636d203ae9390d818063fc590c8ce3adcb4a702b8570'],
 ['subtract','a - b','44, 2','2a3750957741f172e60a9318691a379850b061d39d92fb5a044350625a662e8f'],
 ['multiply','a * b','6, 7','daf102366f2bf8241498ee05ccf819c4cb6cda446996df0871321619fddd55d0'],
 ['intermediate','(a + b) - b','9223372036854775807, 1','7f1d18d4959efef754424d1884e81a3483a77938a0d5a37b5ea402e49582a0d9']
];
assert.equal(process.argv.length,6,'usage: node tools/gradual-scalar-wasm-parity.mjs /wasm-tree /llvm-compiler /clang /wasm-ld');
const [repo,compiler,clang]=process.argv.slice(2,5).map(p=>fs.realpathSync(p));
// LLD selects its driver from argv[0]; preserve the wasm-ld symlink name.
const wasmLinker=path.resolve(process.argv[5]);
assert.match(path.basename(wasmLinker),/^wasm-ld(?:-[0-9]+)?$/);
fs.accessSync(wasmLinker,fs.constants.X_OK);
const {compileOresToWasm,readBoundedRegularFile}=await import(pathToFileURL(path.join(repo,'scripts/compile-ores.mjs')).href);
const compilerSha256=hash((await readBoundedRegularFile(compiler,256*1024*1024)).bytes);
const root=fs.mkdtempSync(path.join(os.tmpdir(),'atto-gradual-wasm-'));
let passed=0;
try{
 for(const [name,expr,args,pin] of cases){
  const source=Buffer.from('fnc calculate(int a, int b): int { return '+expr+'; }\n'+'pub fnc main(): int { return calculate('+args+'); }\n');
  assert.equal(hash(source),pin);
  const src=path.join(root,name+'.atto'),output=path.join(root,name+'.wasm');
  fs.writeFileSync(src,source,{flag:'wx',mode:0o400});
  const overflow=name==='intermediate';
  let receipt;
  try {
   receipt=await compileOresToWasm({compiler,compilerSha256,source:src,output,clang,wasmLinker,operatorProfile:'canonical-i64-v5',...(overflow?{checkedOverflowOperation:'sadd'}:{})});
  }catch(error){
   if(overflow){
    try {
     assert.equal(hash((await readBoundedRegularFile(compiler,256*1024*1024)).bytes),compilerSha256);
     assert.ok(fs.readFileSync(src).equals(source));
     const p=spawnSync(compiler,['--tree-shake','--tree-shake-root=main','--target=wasm32',src],{cwd:root,timeout:30000,maxBuffer:2*1024*1024});
     if(p.error)throw p.error;
     assert.equal(p.status,0);assert.equal(p.signal,null);
     assert.equal(hash((await readBoundedRegularFile(compiler,256*1024*1024)).bytes),compilerSha256);
     assert.ok(fs.readFileSync(src).equals(source));
     const ir=new TextDecoder('utf-8',{fatal:true}).decode(p.stdout);
     console.log(JSON.stringify({fixture:name,source_sha256:pin,compiler_sha256:compilerSha256,diagnostic_ir_sha256:hash(p.stdout),...summarizeOverflowIr(ir),bridge_admitted:false}));
    }catch(diagnosticError){console.error('WASM_IR_DIAGNOSTIC_UNAVAILABLE',String(diagnosticError).slice(0,300));}
   }
   throw error; // Never bypass the original bridge admission failure.
  }
  const raw=(await readBoundedRegularFile(output,1048576)).bytes;
  assert.equal(receipt.sourceSha256,pin);assert.equal(receipt.compilerSha256,compilerSha256);assert.equal(receipt.wasmSha256,hash(raw));
  assert.match(receipt.llvmIrSha256,/^[0-9a-f]{64}$/);
  const mod=new WebAssembly.Module(raw);assert.deepEqual(WebAssembly.Module.imports(mod),[]);
  const instance=new WebAssembly.Instance(mod,{});
  assert.equal(typeof instance.exports.main,'function');
  if(overflow)assert.throws(()=>instance.exports.main(),WebAssembly.RuntimeError);
  else assert.equal(instance.exports.main(),42n);
  assert.ok(fs.readFileSync(src).equals(source));
  console.log(JSON.stringify({fixture:name,source_sha256:pin,compiler_sha256:compilerSha256,ir_sha256:receipt.llvmIrSha256,wasm_sha256:hash(raw),result:overflow?'overflow':42,independent_compiler:false,check_elision:false}));
  passed++;
 }
 assert.equal(passed,4);
 console.log('LIVE_LLVM_WASM_INTEGRATION_EXECUTED fixtures=4 guests=4 independent_compiler=false');
}finally{fs.rmSync(root,{recursive:true,force:true});}
