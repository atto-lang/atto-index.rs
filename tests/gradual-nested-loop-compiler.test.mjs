import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {admitNestedLoop} from '../formal/gradual_nested_loop_admission.mjs';
assert.equal(process.argv.length,3);
const compiler=realpathSync(process.argv[2]),hash=b=>createHash('sha256').update(b).digest('hex');
const root=mkdtempSync(join(tmpdir(),'atto-nested-'));
const cases=[
 ['plain','i = i + 1;','j = j + 1;'],
 ['commuted','i = 1 + i;','j = 1 + j;']
];
function run(args){const p=spawnSync(compiler,args,{timeout:45000,maxBuffer:1048576});if(p.error)throw p.error;assert.equal(p.status,0,String(p.stderr));assert.equal(p.signal,null);assert.equal(p.stderr.length,0);return p.stdout;}
try{
 for(const [name,outer,inner] of cases){
  const source=Buffer.from('fnc nested(int n, int m): int { let int i = 0; while i < n { let int j = 0; while j < m { '+inner+' } '+outer+' } return i; }\npub fnc main(): int { return nested(2, 3); }\n');
  const src=join(root,name+'.atto'),unit='src/'+name+'.atto';
  writeFileSync(src,source,{flag:'wx'});const args=['--index-cfg-v1',src,unit],raw=run(args);
  assert.ok(raw.length&&raw.equals(run(args)),'CFG replay');
  const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
  assert.equal(doc.producer,'atto-source.rs');assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,hash(source));
  const result=admitNestedLoop(doc);assert.equal(result.status,'CONDITIONAL_MODEL_CANDIDATE');
  assert.equal(result.check_elision,false);assert.ok(result.preconditions.every(p=>p.status==='unproven'));assert.ok(readFileSync(src).equals(source));
  console.log(JSON.stringify({fixture:name,source_sha256:hash(source),cfg_sha256:hash(raw),result}));
 }
 console.log('NESTED_LOOP_COMPILER_ADMISSION_PASS fixtures=2 CONDITIONAL_MODEL_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
