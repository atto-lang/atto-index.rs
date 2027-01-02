// Pure fixture inputs. No database or production service is opened.
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawnSync,execFileSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';

const git=execFileSync('git',['rev-parse','--absolute-git-dir'],{encoding:'utf8'}).trim();
function evaluate(t,lines,{exit='0',limit=''}={}){
  const cwd=mkdtempSync(join(tmpdir(),'atto-receipts-'));
  t.after(()=>rmSync(cwd,{recursive:true,force:true}));
  symlinkSync(resolve('qualification'),join(cwd,'qualification'),'dir');
  writeFileSync(join(cwd,'samples.log'),lines.join('\n'));
  const result=spawnSync(process.execPath,['qualification/receipt.mjs','sqlite','samples.log',exit],
    {cwd,encoding:'utf8',env:{...process.env,GIT_DIR:git,GITHUB_STEP_SUMMARY:'',ATTO_SCALE:'large',
      ATTO_FULL:'true',ATTO_P95_MS:limit}});
  assert.equal(result.stderr,'');
  const report=JSON.parse(readFileSync(join(cwd,'verification-results/sqlite.json')));
  assert.equal(result.status,report.passed?0:1);
  return report;
}
const rows=['ATTO_LOAD {"pages":10000}'];
for(const [files,fast_snapshot] of [[10000,true],[100000,false],[100000,true]]){
  rows.push('ATTO_INVENTORY '+JSON.stringify({files,fast_snapshot}));
  for(const readers of [16,32,64,128])rows.push('ATTO_SWEEP '+JSON.stringify({
    files,fast_snapshot,readers,later_us:{p95:501000}}));
}
test('keeps both plans and only enforces a configured limit',t=>{
  const result=evaluate(t,rows);
  assert.ok(result.passed);
  assert.equal(result.warnings.length,12);
  assert.ok(evaluate(t,rows,{limit:'501'}).passed);
  assert.equal(evaluate(t,rows,{limit:'500'}).passed,false);
});
test('incomplete, repeated and failed measurements stay failed',t=>{
  assert.equal(evaluate(t,rows.slice(0,-1)).passed,false);
  assert.equal(evaluate(t,[...rows.slice(0,-1),rows.at(-2)]).passed,false);
  assert.equal(evaluate(t,rows,{exit:'1'}).passed,false);
});
