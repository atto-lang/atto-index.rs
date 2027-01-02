import test from 'node:test';
import assert from 'node:assert/strict';
import {pathToFileURL} from 'node:url';
import {join} from 'node:path';
import {ENGINES,REPO,openPage} from './harness.mjs';

for (const engine of ENGINES) {
  test(engine+' shows historical cohorts, imports once and keeps labels as text',async t=>{
    const page=await openPage(t,engine);
    await page.goto(pathToFileURL(join(REPO,'qualification/history.html')).href);
    const rows=page.locator('#latency tr');
    const starting=await rows.count();
    assert.ok(starting>=16);
    const probe='<b>untrusted label</b>';
    const data={schema:'atto-qualification-v1',revision:'e'.repeat(40),job:'protocols',
      run:'99999999999',profile:'large',passed:true,cpu:probe,
      metrics:[{kind:'CLIENTS',data:{clients:128,proxy:true,requests:1536,
        p50_us:410000,p95_us:510000,p99_us:610000}}]};
    const file=(name,bytes)=>({name,mimeType:'application/json',buffer:Buffer.from(bytes)});
    const good=file('run.json',JSON.stringify(data));
    await page.locator('#files').setInputFiles([good,good,file('invalid.json','oops')]);
    await page.waitForFunction(()=>document.getElementById('status').textContent.includes('1 invalid'));
    assert.equal(await rows.count(),starting+1);
    assert.equal(await page.locator('#runs b').count(),0);
    assert.ok((await page.locator('#runs').textContent()).includes(probe));
    const imported=rows.filter({hasText:data.run});
    assert.equal(await imported.locator('.warn').textContent(),'510.00');
    await page.selectOption('#filter','SWEEP');
    assert.ok(await rows.count()>0);
    assert.equal(await imported.count(),0);
    await page.selectOption('#filter','CLIENTS');
    assert.equal(await imported.count(),1);
    assert.deepEqual(page.problems,[]);
  });
}
