import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {admitAffineLoop} from '../formal/gradual_affine_loop_admission.mjs';
assert.equal(process.argv.length,3);
const compiler=realpathSync(process.argv[2]),hash=b=>createHash('sha256').update(b).digest('hex');
const root=mkdtempSync(join(tmpdir(),'atto-affine-'));
const cases=[
 ['counter_first','let int i = 0; let int s = a;','i = i + 1; s = s + 1;'],
 ['accumulator_first','let int s = a; let int i = 0;','s = s + 1; i = i + 1;']
];
function run(args){const p=spawnSync(compiler,args,{timeout:45000,maxBuffer:1048576});if(p.error)throw p.error;assert.equal(p.status,0,String(p.stderr));assert.equal(p.signal,null);assert.equal(p.stderr.length,0);return p.stdout;}
try{
 for(const [name,init,body] of cases){
  const source=Buffer.from('fnc accumulate(int n, int a): int { '+init+' while i < n { '+body+' } return s; }\npub fnc main(): int { return accumulate(2, 40); }\n');
  const src=join(root,name+'.atto'),unit='src/'+name+'.atto';
  writeFileSync(src,source,{flag:'wx'});const args=['--index-cfg-v1',src,unit],raw=run(args);
  assert.ok(raw.length&&raw.equals(run(args)),'CFG replay');
  const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
  assert.equal(doc.producer,'atto-source.rs');assert.equal(doc.unit,unit);assert.equal(doc.source_sha256,hash(source));
  const result=admitAffineLoop(doc);assert.equal(result.status,'CONDITIONAL_MODEL_CANDIDATE');
  assert.equal(result.check_elision,false);assert.ok(result.preconditions.every(p=>p.status==='unproven'));assert.ok(readFileSync(src).equals(source));
  console.log(JSON.stringify({fixture:name,source_sha256:hash(source),cfg_sha256:hash(raw),result}));
 }
 console.log('AFFINE_LOOP_COMPILER_ADMISSION_PASS fixtures=2 CONDITIONAL_MODEL_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
