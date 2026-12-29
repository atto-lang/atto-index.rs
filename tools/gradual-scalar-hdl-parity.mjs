// Restricted checked namespace hardware profile, not full-program parity.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
const hash=b=>createHash('sha256').update(b).digest('hex');
const min=-(1n<<63n),max=(1n<<63n)-1n;
const points=[min,min+1n,-2n,-1n,0n,1n,2n,max-1n,max];
const fits=v=>v>=min&&v<=max;
const cases=[['add','a + b',(a,b)=>a+b],['subtract','a - b',(a,b)=>a-b],['multiply','a * b',(a,b)=>a*b],['intermediate','(a + b) - b',(a,b)=>fits(a+b)?a:null]];
const sourceFor=expr=>'namespace parity;\npub fnc calculate(int a, int b): int { return '+expr+'; }\n';
const hex=n=>"64'h"+BigInt.asUintN(64,n).toString(16).padStart(16,'0');
function vector(oracle,a,b){
 const v=oracle(a,b);return v===null||!fits(v)?{fault:1,value:0n}:{fault:0,value:v};
}
assert.equal(process.argv.length,3,'usage: node tools/gradual-scalar-hdl-parity.mjs /absolute/hdl-tree');
const repo=fs.realpathSync(process.argv[2]);
const {compileCheckedNamespaceProvider}=await import(pathToFileURL(path.join(repo,'src/compiler.mjs')).href);
const dir=fs.mkdtempSync(path.join(os.tmpdir(),'atto-gradual-hdl-'));
function run(exe,args){
 const r=spawnSync(exe,args,{cwd:dir,encoding:'utf8',timeout:120000,maxBuffer:8388608});
 if(r.error)throw r.error;
 assert.equal(r.signal,null);assert.equal(r.status,0,exe+' '+r.stderr+' '+r.stdout);return r.stdout;
}
let counts=[0,0],rejected=0,simulated=0;
try{
 for(const [name,expr,oracle] of cases){
  const source=sourceFor(expr);
  const {systemVerilog}=compileCheckedNamespaceProvider(source,'parity','calculate',2);
  assert.equal(systemVerilog,compileCheckedNamespaceProvider(source,'parity','calculate',2).systemVerilog);
  const rows=[];
  for(const a of points)for(const b of points){
   const {fault,value}=vector(oracle,a,b);counts[fault]++;
   rows.push('in_a='+hex(a)+'; in_b='+hex(b)+'; #1; if (out_fault !== 1\'b'+fault+' || out_result !== '+hex(value)+') $fatal(1,"vector '+rows.length+'");');
  }
  assert.equal(rows.length,81);
  const tb=['module tb; reg signed [63:0] in_a,in_b; wire signed [63:0] out_result; wire out_fault;',
   'ores_provider_calculate dut(.in_a(in_a),.in_b(in_b),.out_result(out_result),.out_fault(out_fault));',
   'initial begin',...rows,'$display("PARITY_VECTOR_PASS 81"); $finish; end endmodule'].join('\n');
  fs.writeFileSync(path.join(dir,'dut.sv'),systemVerilog);fs.writeFileSync(path.join(dir,'tb.sv'),tb);
  run('iverilog',['-g2012','-s','tb','-o','sim','dut.sv','tb.sv']);
  assert.match(run('vvp',['sim']),/^PARITY_VECTOR_PASS 81$/m);
  run('yosys',['-Q','-T','-p','read_verilog -sv dut.sv; hierarchy -check -top ores_provider_calculate; proc; opt; check -assert; write_verilog netlist.v']);
  run('iverilog',['-g2012','-s','tb','-o','net-sim','netlist.v','tb.sv']);
  assert.match(run('vvp',['net-sim']),/^PARITY_VECTOR_PASS 81$/m);
  simulated+=162;
  const mutant=systemVerilog.replace(/assign out_fault = [^;]+;/,"assign out_fault = 1'b0;");
  assert.notEqual(mutant,systemVerilog);
  fs.writeFileSync(path.join(dir,'mutant.sv'),mutant);
  run('iverilog',['-g2012','-s','tb','-o','mut-sim','mutant.sv','tb.sv']);
  const bad=spawnSync('vvp',['mut-sim'],{cwd:dir,encoding:'utf8',timeout:30000,maxBuffer:1048576});
  if(bad.error)throw bad.error;
  assert.equal(bad.signal,null);assert.equal(bad.status,1);assert.match(bad.stdout,/FATAL:.*vector /);rejected++;
  console.log(JSON.stringify({fixture:name,source_sha256:hash(source),rtl_sha256:hash(systemVerilog),
   netlist_sha256:hash(fs.readFileSync(path.join(dir,'netlist.v'))),rtl_vectors:81,netlist_vectors:81,profile:'checked-namespace-provider',check_elision:false}));
 }
 assert.deepEqual(counts,[230,94]);assert.equal(simulated,648);assert.equal(rejected,4);
 assert.throws(()=>compileCheckedNamespaceProvider(sourceFor('a / b'),'parity','calculate',2),e=>e.code==='E_NAMESPACE_PROFILE');
 console.log('LIVE_HDL_EXECUTED designs=4 rtl_vectors=324 netlist_vectors=324 mutant_rejections=4 division=UNSUPPORTED');
}finally{fs.rmSync(dir,{recursive:true,force:true});}
