import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync,writeFileSync,symlinkSync,truncateSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {spawnSync} from 'node:child_process';
const sha=b=>createHash('sha256').update(b).digest('hex');
const root=mkdtempSync(join(tmpdir(),'atto-cfg-fingerprint-'));
try{
 const source=Buffer.from('fnc main():int{return 42;}'),unit='src/😀';
 const doc={schema:'atto-index-scalar-cfg-v1',producer:'reference',unit,source_sha256:sha(source),scope:'normal-flow-scalar-ssa',functions:[{name:'main',ret:'int',entry:'start',params:[],blocks:[{id:'start',params:[],ops:[{id:0,type:'int',op:'ConstantI64',integer:'42'}],term:{op:'return',value:0}}]}]};
 const cfg=Buffer.from(JSON.stringify(doc));
 writeFileSync(join(root,'source'),source);writeFileSync(join(root,'cfg'),cfg);symlinkSync(join(root,'cfg'),join(root,'link'));writeFileSync(join(root,'large'),'');truncateSync(join(root,'large'),16*1024*1024+1);
 const cli=fileURLToPath(new URL('./scalar_cfg_fingerprint_cli.mjs',import.meta.url));
 const args=[cli,join(root,'cfg'),join(root,'source'),unit,'reference',sha(cfg),sha(source)];
 const run=a=>spawnSync(process.execPath,a,{encoding:'utf8',timeout:10000});
 const ok=run(args);assert.equal(ok.status,0,ok.stderr);assert.equal(JSON.parse(ok.stdout).merge_eligible,false);
 const transitive=run([cli,'--transitive',...args.slice(1)]);assert.equal(transitive.status,0,transitive.stderr);
 const report=JSON.parse(transitive.stdout);assert.equal(report.schema,'atto-scalar-cfg-transitive-v1');assert.equal(report.components.length,1);assert.equal(report.components[0].recursive,false);assert.equal(report.can_reuse_analysis,false);
 const negatives=[[1,join(root,'link')],[1,join(root,'large')],[1,root],[5,'0'.repeat(64)],[6,'0'.repeat(64)],[4,'wrong']];
 for(const [i,x] of negatives){const a=args.slice();a[i]=x;const r=run(a);assert.equal(r.status,1,r.stderr);assert.equal(r.stdout,'');const t=run([cli,'--transitive',...a.slice(1)]);assert.equal(t.status,1,t.stderr);assert.equal(t.stdout,'')}
 console.log(JSON.stringify({positive:2,rejected:2*negatives.length}));
}finally{rmSync(root,{recursive:true,force:true})}
