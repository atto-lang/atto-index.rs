import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync,statSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {admitBorrowReport} from '../formal/borrow_report_admission.mjs';
const [compilerArg,compilerGitSha]=process.argv.slice(2);
assert.match(compilerGitSha,/^[0-9a-f]{40}$/);
const compiler=realpathSync(compilerArg),root=mkdtempSync(join(tmpdir(),'atto-borrow-live-'));
const hash=b=>createHash('sha256').update(b).digest('hex');
const cls='define class C as pub let int x = 1; pub get(): int { return self.x; } end\n';
const fixtures=[
 ['shared','pub fnc main(): int { val c = new C(); val v = borrow! c; return v.x + c.x; }',0,'RECORDED_EVENTS_AGREE_ACCEPT',null],
 ['mutable','pub fnc main(): int { let c = new C(); val w = borrow! mut c; return w.x; }',0,'RECORDED_EVENTS_AGREE_ACCEPT',null],
 ['scope_move','pub fnc main(): int { let c = new C(); block { val v = borrow! c; val n = v.x; } val m = take! c; return m.x; }',0,'RECORDED_EVENTS_AGREE_ACCEPT',null],
 ['loop_loan','pub fnc main(): int { val int n = 3; val c = new C(); while n > 0 { val v = borrow! c; val y = v.x; } return c.x; }',0,'RECORDED_EVENTS_AGREE_ACCEPT',null],
 ['break_continue','pub fnc main(): int { val int n = 3; loop { val int k = n; if k > 1 then break; fi continue; } return n; }',0,'RECORDED_EVENTS_AGREE_ACCEPT',null],
 ['use_after_move','pub fnc main(): int { val a = new C(); val b = take! a; return a.x; }',1,'DIAGNOSTIC_PREFIX_AGREE_REJECT','E_MOVED'],
 ['exclusive_conflict','pub fnc main(): int { let c = new C(); val w = borrow! mut c; return c.x + w.x; }',1,'DIAGNOSTIC_PREFIX_AGREE_REJECT','E_BORROW'],
 ['branch_move','pub fnc main(): int { val int x = 1; val c = new C(); if x > 0 then val d = take! c; fi return c.x; }',1,'DIAGNOSTIC_PREFIX_AGREE_REJECT','E_MOVED'],
 ['escape','pub fnc main(): int { let c = new C(); val v = borrow! c; val alias = v; return 1; }',1,'DIAGNOSTIC_PREFIX_AGREE_REJECT','E_BORROW'],
 ['reassignment','pub fnc main(): int { let int x = 1; x = 2; return x; }',0,'GRAPH_UNAVAILABLE',null],
 ['method','pub fnc main(): int { val c = new C(); return c.get(); }',0,'GRAPH_UNAVAILABLE',null]
];
function run(args){
 const p=spawnSync(compiler,args,{timeout:45000,maxBuffer:1048576});
 if(p.error)throw p.error;assert.equal(p.signal,null);assert.ok([0,1].includes(p.status),String(p.stderr));return p;
}
try{
 for(const [name,body,exit,status,code] of fixtures){
  const source=Buffer.from(cls+body+'\n'),src=join(root,name+'.atto'),report=join(root,name+'.jsonl');
  writeFileSync(src,source,{flag:'wx'});
  const base=run(['--check',src]);
  const args=['--check',src,'--borrow-report',report,'--compiler-git-sha',compilerGitSha,'--case',name];
  const withReport=run(args);
  assert.equal(base.status,exit);assert.equal(withReport.status,exit);
  assert.ok(base.stdout.equals(withReport.stdout)&&base.stderr.equals(withReport.stderr),'instrumentation changed diagnostics');
  assert.ok(statSync(report).size<=4*1024*1024,'report byte budget');
  const raw=readFileSync(report);assert.ok(raw.length>0);
  rmSync(report);const again=run(args);assert.equal(again.status,exit);
  assert.ok(statSync(report).size<=4*1024*1024&&raw.equals(readFileSync(report)),'report replay mismatch');
  const decoded=new TextDecoder('utf-8',{fatal:true}).decode(raw);
  assert.ok(decoded.endsWith('\n'));
  const rows=decoded.slice(0,-1).split('\n').map(x=>JSON.parse(x));
  const mains=rows.filter(x=>x.function==='main');assert.equal(mains.length,1);
  const result=admitBorrowReport(mains[0],{sourcePath:src,sourceSha256:hash(source),compilerGitSha,case:name,function:'main'});
  assert.equal(result.status,status);assert.equal(result.code,code);assert.equal(result.check_elision,false);
  assert.ok(readFileSync(src).equals(source));
  console.log(JSON.stringify({fixture:name,source_sha256:hash(source),report_sha256:hash(raw),result}));
 }
 console.log('LIVE_RUST_BORROW_REPLAY_PASS fixtures=11 accepts=5 rejects=4 unavailable=2 RECORDED_EVENTS_ONLY');
}finally{rmSync(root,{recursive:true,force:true});}
