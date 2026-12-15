import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
const root=process.argv[2];
assert.ok(root,'usage: node wasm_transport_identity.mjs PINNED_WASM_REPO');
const pinned=[['scripts/delegated-index-v1.mjs','9ff61a39f1345ad6a0974a45228ea202073788ee'],['scripts/restricted-build-environment.mjs','9df17c64824272e2bcb512a4bd75340b1c7b81c7']];
// Pin the exact public source blobs before importing executable code.
for(const [path,want] of pinned){
  const bytes=readFileSync(resolve(root,path));
  const got=createHash('sha1').update('blob '+bytes.length+'\0').update(bytes).digest('hex');
  assert.equal(got,want,path);
}
const {validateIndexUnit,validateDelegatedIndexFacts,validateDelegatedIndexCfg}=await import(pathToFileURL(resolve(root,pinned[0][0])).href);
let count=0,rejected=0;
for(let cp=0;cp<=0x10ffff;cp++){
  const unit='a/'+String.fromCodePoint(cp)+'/b';
  const expected=!(cp<32||(cp>=127&&cp<=159)||(cp>=0xd800&&cp<=0xdfff)||[46,47,58,92].includes(cp));
  let actual=true;try{validateIndexUnit(unit)}catch{actual=false}
  assert.equal(actual,expected,'cp '+cp);count++;if(!actual)rejected++;
}
let boundary=0;
for(const [u,ok] of [['a/b',true],['a/./b',false],['a/../b',false],['a//b',false],['/a',false],['a/',false],['',false],['.',false],['..',false],['a/.../b',true],['a/e\u0301/b',true],['a/é/b',true],['a/\ud800/b',false],['a/\udc00/b',false],['a/\ud800\udc00/b',true],['a/\u202e/b',true],[null,false],[42,false],['x'.repeat(4*1024*1024),true],['x'.repeat(4*1024*1024+1),false]]){
  if(ok)validateIndexUnit(u);else assert.throws(()=>validateIndexUnit(u));boundary++;
}
const unit='logical/日本😀', source='fnc main(): int { return 42; }\n';
const sha=x=>createHash('sha256').update(x).digest('hex'),hash=sha(source);
const h={kind:'unit',schema:'atto-index-facts-v1',compiler:'atto-source.llvm',compiler_version:'test-only',unit,source_sha256:hash,outcome:'accepted',diagnostic:null};
const f={kind:'function',id:'main/0',coverage:'partial'};
const wire=(...rows)=>Buffer.from(rows.map(x=>JSON.stringify(x)).join('\n')+'\n');
const bytes=wire(h,f),r=validateDelegatedIndexFacts(bytes,unit,hash);
assert.equal(r.producer,'atto-source.llvm');assert.equal(r.executionBackend,'atto-source.wasm');assert.equal(r.scope,'delegated-partial-facts');assert.equal(r.factsSha256,sha(bytes));assert.equal(r.jsonl,bytes.toString('utf8'));
let bad=0;for(const b of [wire({...h,compiler:'atto-source.wasm'},f),wire({...h,unit:'other'},f),wire({...h,source_sha256:'0'.repeat(64)},f),wire({...h,outcome:'rejected'},f),wire(h,{...f,coverage:'full'}),wire(h),wire(h,h,f),wire(h,null),bytes.subarray(0,-1),Buffer.concat([bytes.subarray(0,-1),Buffer.from([255,10])]),Buffer.alloc(4*1024*1024+1,10)]){assert.throws(()=>validateDelegatedIndexFacts(b,unit,hash));bad++;}
const cfg={schema:'atto-index-scalar-cfg-v1',producer:'atto-source.llvm',scope:'normal-flow-scalar-ssa',unit,source_sha256:hash,functions:[{}]};
const cb=wire(cfg), cr=validateDelegatedIndexCfg(cb,unit,hash);assert.equal(cr.cfgSha256,sha(cb));assert.equal(cr.json,cb.toString('utf8'));assert.equal(cr.producer,'atto-source.llvm');
for(const b of [wire({...cfg,producer:'atto-source.wasm'}),wire({...cfg,scope:'full'}),wire({...cfg,unit:'other'}),wire({...cfg,source_sha256:'0'.repeat(64)}),wire({...cfg,functions:[]}),wire({...cfg,functions:Array(65).fill({})}),cb.subarray(0,-1),Buffer.from([255,10]),Buffer.alloc(1024*1024+1,10)]){assert.throws(()=>validateDelegatedIndexCfg(b,unit,hash));bad++;}
console.log(JSON.stringify({count,rejected,boundary,positiveReceipts:2,negativeReceipts:bad}));
