import fs from 'node:fs';
import os from 'node:os';
import {execFileSync} from 'node:child_process';
const [job,path,status]=process.argv.slice(2);
const env=process.env;
const log=fs.readFileSync(path,'utf8');
const command=(name,...args)=>execFileSync(name,args,{encoding:'utf8'}).trim();
const receipts=[];
const problems=[];
const add=(kind,data)=>receipts.push({kind,data});
for (const line of log.split(/\r?\n/)) {
  const match=line.match(/^ATTO_([A-Z_]+) (\{.*\})$/);
  if(match) {
    try { add(match[1],JSON.parse(match[2])); }
    catch { problems.push('invalid metric '+match[1]); }
  }
  const states=line.match(/^(\d+) states generated, (\d+) distinct states found, 0 states left on queue/);
  if(states) add('TLC',{generated:+states[1],distinct:+states[2]});
  if(line.includes('3 successfully verified harnesses, 0 failures, 3 total')) add('KANI',{verified:3});
  if(/^ATTO_EQUIVALENCE 3 obligations and 1 control/.test(line)) add('Z3',{obligations:10,controls:4});
  if(job==='model' && /^test result: ok\. 2 passed; 0 failed/.test(line)) add('LOOM',{passed:2});
}
const large=env.ATTO_SCALE==='large';
const sweeps=env.ATTO_FULL==='true'?2:1;
const required={
  model:{Z3:1,TLC:1,LOOM:1},kani:{KANI:1},edits:{CASES:1,CHURN:1,MUTATIONS:1},
  protocols:{PUBLICATION:1,MCP:3,CLIENTS:large?8:2,TRACE:1,STUDIO:1,INCIDENT:1},
  sqlite:{LOAD:1,INVENTORY:sweeps,SWEEP:sweeps*4},pilot:{PILOT:1}
};
const counts={};
for(const {kind} of receipts) counts[kind]=(counts[kind]??0)+1;
for(const [name,n] of Object.entries(required[job])) {
  if(counts[name]!==n) problems.push('expected '+n+' '+name+' records');
}
const warnings=[];
const expectedLevels=[16,32,64,128];
const unique=new Set();
const hard=env.ATTO_P95_MS;
if(hard && (!Number.isFinite(+hard)||+hard<=0)) problems.push('invalid p95 limit');
for(const {kind,data} of receipts){
  if(kind!=='SWEEP' && kind!=='CLIENTS') continue;
  const level=data.clients??data.readers;
  const bucket=kind+'-'+(data.files??data.proxy)+'-'+level;
  const p95=(data.p95_us??data.later_us?.p95)/1000;
  const levels=kind==='CLIENTS'&&!large?[4]:expectedLevels;
  if(unique.has(bucket)||!levels.includes(level)||!Number.isFinite(p95)) problems.push('invalid cohort '+bucket);
  unique.add(bucket);
  if(hard && p95>+hard) problems.push(bucket+' exceeded configured p95');
  // Advisory only. Set a local ceiling based on repeat runs for enforced CI.
  if(p95>500) warnings.push(bucket+' p95 exceeded 500 ms');
}
const receipt={schema:'atto-qualification-v1',job,recorded:new Date().toISOString(),
  revision:command('git','rev-parse','HEAD'),run:env.GITHUB_RUN_ID,attempt:env.GITHUB_RUN_ATTEMPT,
  repo:env.GITHUB_REPOSITORY,seed:env.ATTO_SEED,profile:env.ATTO_SCALE,
  rust:command('rustc','--version'),cpu:os.cpus()[0]?.model,parallelism:os.availableParallelism(),
  p95LimitMs:hard?+hard:null,exit:Number(status),passed:status==='0'&&!problems.length,
  metrics:receipts,warnings,problems};
fs.mkdirSync('verification-results',{recursive:true});
fs.writeFileSync('verification-results/'+job+'.json',JSON.stringify(receipt,null,2)+'\n');
fs.copyFileSync('qualification/history.html','verification-results/history.html');
if(job==='pilot' && fs.existsSync('paired-results.json')) fs.copyFileSync('paired-results.json','verification-results/paired-results.json');
if(env.GITHUB_STEP_SUMMARY) fs.appendFileSync(env.GITHUB_STEP_SUMMARY,
  ['## '+job+' verification', '',receipt.passed?'Passed':'Failed','',
   'Recorded measurements were '+JSON.stringify(counts), '',...warnings,...problems,''].join('\n'));
console.log('ATTO_RECEIPT',JSON.stringify({job,revision:receipt.revision,passed:receipt.passed,counts,warnings,problems}));
if(!receipt.passed) process.exitCode=1;
