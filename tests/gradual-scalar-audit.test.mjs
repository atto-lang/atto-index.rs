import assert from 'node:assert/strict';
import {auditScalarCfg, compareRustAudit} from '../formal/gradual_scalar_audit.mjs';

const arg=(id,index)=>({id,type:'int',op:'Argument',integer:String(index)});
const num=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const bin=(id,op,left,right,type='int')=>({id,type,op,left,right});
const ret=value=>({op:'return',value});
const edge=target=>({target,args:[]});
const blk=(id,ops,term)=>({id,params:[],ops,term});
const fixture=()=>({schema:'atto-index-scalar-cfg-v1',producer:'synthetic-test-only',unit:'fixture.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',functions:[
 {name:'guarded',ret:'int',entry:'b0',params:['int'],blocks:[
  blk('b0',[arg(0,0),num(1,0),bin(2,'GreaterThanI64',0,1,'bool')],{op:'branch',condition:2,yes:edge('b1'),no:edge('b2')}),
  blk('b1',[num(3,1),bin(4,'CheckedSubtract',0,3)],ret(4)),
  blk('b2',[num(5,1),bin(6,'CheckedSubtract',0,5)],ret(6))]},
 {name:'main',ret:'int',entry:'b0',params:[],blocks:[blk('b0',[num(0,43),{id:1,type:'int',op:'Call',target:'guarded',args:[0]}],ret(1))]}
]});
const a=auditScalarCfg(fixture(),'guarded');
assert.deepEqual(a.obligations.map(o=>o.result),['model_safe','unknown']);
assert.ok(a.obligations.every(o=>o.disposition==='no_change_requested'));
assert.equal(auditScalarCfg(fixture(),'main').reason,'opaque_call');
assert.throws(()=>auditScalarCfg(fixture(),'missing'),/selector/);
const reversed=fixture();const t=reversed.functions[0].blocks[0].term;
[t.yes,t.no]=[t.no,t.yes];
assert.deepEqual(auditScalarCfg(reversed,'guarded').obligations.map(o=>o.result),['unknown','model_safe']);
const missing=fixture();missing.functions[0].blocks[1].ops[1].left=99;
assert.throws(()=>auditScalarCfg(missing,'guarded'),/missing SSA use/);
const wrong=fixture();wrong.functions[0].blocks[1].ops[1].left=5;
assert.throws(()=>auditScalarCfg(wrong,'guarded'),/dominance/);
const contradiction=fixture();const entry=contradiction.functions[0].blocks[0];entry.ops[1].integer='9223372036854775807';
assert.equal(auditScalarCfg(contradiction,'guarded').reason,'unvalidated_contradiction');
const join=fixture();const j=join.functions[0];j.blocks[0].term.no.target='b1';j.blocks.pop();
// Dense IDs and reachability remain valid; duplicate edge must not produce evidence.
assert.equal(auditScalarCfg(join,'guarded').reason,'duplicate_edge');
const tooMany=fixture();tooMany.functions[0].blocks[0].ops=Array.from({length:4097},()=>num(0,0));
assert.throws(()=>auditScalarCfg(tooMany,'guarded'),/definition budget/);
const min=-(1n<<63n),max=(1n<<63n)-1n;
const points=[min,min+1n,-2n,-1n,0n,1n,2n,max-1n,max];
let comparisons=0;
for(const x of points)for(const y of points)for(const op of ['CheckedAdd','CheckedSubtract','CheckedMultiply','CheckedDivide']){
 const d=fixture();d.functions=[{name:'main',ret:'int',params:[],entry:'b0',blocks:[blk('b0',[num(0,x),num(1,y),bin(2,op,0,1)],ret(2))]}];
 let safe;
 if(op==='CheckedDivide')safe=y!==0n&&!(x===min&&y===-1n);
 else {const z=op==='CheckedAdd'?x+y:op==='CheckedSubtract'?x-y:x*y;safe=z>=min&&z<=max;}
 assert.equal(auditScalarCfg(d,'main').obligations[0].result,safe?'model_safe':'unknown');
 comparisons++;
}
console.log(JSON.stringify({syntheticArithmeticComparisons:comparisons,negativeAndBranchCases:9,guestExecution:'NOT_EXECUTED'}));

// Synthetic receipt controls only: no compiler or guest is invoked here.
const rustFixture=fixture();rustFixture.producer='atto-source.rs';
const ids={source:rustFixture.source_sha256,cfg:'1'.repeat(64),guest:'2'.repeat(64)};
const rustReport={schema:'atto-gradual-scalar-audit-v1',producer:rustFixture.producer,unit:rustFixture.unit,
 source_sha256:ids.source,cfg_sha256:ids.cfg,guest_sha256:ids.guest,callable:'guarded',policy:'audit_only',
 evidence:'model_only',analysis:auditScalarCfg(rustFixture,'guarded')};
assert.equal(compareRustAudit(rustFixture,'guarded',rustReport,ids).status,'MODEL_AGREEMENT_ONLY');
const reorder=structuredClone(rustReport);reorder.analysis.obligations.reverse();
assert.equal(compareRustAudit(rustFixture,'guarded',reorder,ids).obligations,2);
for(const mutate of [
 r=>r.source_sha256='3'.repeat(64),
 r=>r.cfg_sha256='3'.repeat(64),
 r=>r.guest_sha256='3'.repeat(64),
 r=>r.callable='main',
 r=>r.evidence='certified',
 r=>r.analysis.obligations.pop(),
 r=>r.analysis.obligations[1]=structuredClone(r.analysis.obligations[0]),
 r=>r.analysis.obligations[1].result='model_safe',
 r=>r.analysis.obligations[0].left=99,
 r=>r.analysis.obligations[0].left=-0, // canonical numeric identity, not JS equality
 r=>r.analysis.obligations[0].disposition='erase_check',
 r=>r.analysis.obligations[0].extra=true,
]){
 const mutant=structuredClone(rustReport);mutate(mutant);
 assert.throws(()=>compareRustAudit(rustFixture,'guarded',mutant,ids));
}
const opaque={...rustReport,callable:'main',analysis:auditScalarCfg(rustFixture,'main')};
assert.equal(compareRustAudit(rustFixture,'main',opaque,ids).coverage,'unsupported');
assert.throws(()=>compareRustAudit(rustFixture,'main',{...opaque,analysis:{...opaque.analysis,reason:'forged'}},ids));
console.log('16 synthetic model agreement/negative cases');


 // Equivalent comparison order must preserve the independent model verdict.
 const symmetricOps=[['LessThanI64','GreaterThanI64'],['LessThanOrEqualI64','GreaterThanOrEqualI64'],['GreaterThanI64','LessThanI64'],['GreaterThanOrEqualI64','LessThanOrEqualI64'],['EqualI64','EqualI64'],['NotEqualI64','NotEqualI64']];
 let symmetricCases=0;
 for(const [op,reverse] of symmetricOps)for(const k of points){
   const lhs=fixture();const o=lhs.functions[0].blocks[0].ops;
   o[1].integer=String(k);o[2].op=op;
   const rhs=structuredClone(lhs);const c=rhs.functions[0].blocks[0].ops[2];
   c.op=reverse;[c.left,c.right]=[c.right,c.left];
   assert.deepEqual(auditScalarCfg(lhs,'guarded'),auditScalarCfg(rhs,'guarded'));
   symmetricCases++;
 }
 console.log(JSON.stringify({symmetricCases}));

import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join as joinPath} from 'node:path';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {fileURLToPath} from 'node:url';
const dir=mkdtempSync(joinPath(tmpdir(),'atto-gradual-audit-'));
try {
 const source=Buffer.from('synthetic source bytes, NOT compiled');
 const cfg=fixture();cfg.source_sha256=createHash('sha256').update(source).digest('hex');
 const srcPath=joinPath(dir,'source.atto'),cfgPath=joinPath(dir,'cfg.json');
 writeFileSync(srcPath,source);writeFileSync(cfgPath,JSON.stringify(cfg));
 const cli=fileURLToPath(new URL('../tools/gradual-scalar-audit.mjs',import.meta.url));
 const invoke=()=>spawnSync(process.execPath,[cli,cfgPath,srcPath,'guarded'],{encoding:'utf8',timeout:5000});
 const good=invoke();assert.equal(good.status,0,good.stderr);
 const parsed=JSON.parse(good.stdout);assert.equal(parsed.evidence,'structural_model_only');
 assert.deepEqual(parsed.analysis.obligations.map(x=>x.result),['model_safe','unknown']);
 writeFileSync(srcPath,'different bytes');const bad=invoke();assert.equal(bad.status,1);
 assert.equal(bad.stdout,'');assert.match(bad.stderr,/source digest mismatch/);
 writeFileSync(cfgPath,Buffer.alloc(1048577));const large=invoke();assert.equal(large.status,1);
 assert.equal(large.stdout,'');assert.match(large.stderr,/input size/);
 console.log('3 actual CLI process cases; synthetic source only');
} finally {rmSync(dir,{recursive:true,force:true});}

const parityDir=mkdtempSync(joinPath(tmpdir(),'atto-gradual-compare-'));
try {
 const source=Buffer.from('synthetic comparison bytes; NOT compiled');
 const guest=Buffer.from([0,97,115,109,1,0,0,0]); // empty module, NOT guest evidence
 const hash=b=>createHash('sha256').update(b).digest('hex');
 const cfg=fixture();cfg.producer='atto-source.rs';cfg.source_sha256=hash(source);
 const payload=JSON.stringify(cfg);
 const report={...rustReport,unit:cfg.unit,source_sha256:hash(source),cfg_sha256:hash(payload),guest_sha256:hash(guest),
   analysis:auditScalarCfg(cfg,'guarded')};
 const files=['cfg.json','source.atto','report.json','guest.wasm'].map(x=>joinPath(parityDir,x));
 writeFileSync(files[0],payload+'\n');writeFileSync(files[1],source);writeFileSync(files[2],JSON.stringify(report));writeFileSync(files[3],guest);
 const cli=fileURLToPath(new URL('../tools/gradual-scalar-audit.mjs',import.meta.url));
 const invoke=()=>spawnSync(process.execPath,[cli,'--compare-rust',files[0],files[1],'guarded',files[2],files[3]],{encoding:'utf8',timeout:5000});
 const good=invoke();assert.equal(good.status,0,good.stderr);assert.equal(JSON.parse(good.stdout).status,'MODEL_AGREEMENT_ONLY');
 writeFileSync(files[0],payload+'\n\n');const bad=invoke();assert.equal(bad.status,1);assert.equal(bad.stdout,'');assert.match(bad.stderr,/transport delimiter/);
 writeFileSync(files[0],payload+'\n');writeFileSync(files[3],Buffer.concat([guest,Buffer.from([0])]));
 const altered=invoke();assert.equal(altered.status,1);assert.equal(altered.stdout,'');assert.match(altered.stderr,/identity mismatch/);
 console.log('3 actual compare CLI process controls; synthetic artifacts only');
} finally {rmSync(parityDir,{recursive:true,force:true});}
