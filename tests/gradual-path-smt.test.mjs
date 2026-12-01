import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {buildPathSmt,classifyPathSmt} from '../formal/gradual_path_smt.mjs';
const [solver,rust]=process.argv.slice(2);
assert.ok(solver,'usage: node test SOLVER [ATTOC]');
const hash=x=>createHash('sha256').update(x).digest('hex');
const run=(exe,args,input)=>{const r=spawnSync(exe,args,{input,encoding:'utf8',timeout:45000,maxBuffer:1048576});
 if(r.error)throw r.error;assert.equal(r.status,0,r.stderr);assert.equal(r.signal,null);assert.equal(r.stderr,'');return r.stdout;};
const c=(id,n)=>({id,type:'int',op:'ConstantI64',integer:String(n)});
const arg=(id,n)=>({id,type:'int',op:'Argument',integer:String(n)});
const bin=(id,type,op,left,right)=>({id,type,op,left,right});
const block=(id,ops,term,params=[])=>({id,params,ops,term});
const edge=(target,args=[])=>({target,args});
const ret=value=>({op:'return',value});
const branch=(condition,yes,no)=>({op:'branch',condition,yes,no});
const jump=edge=>({op:'jump',edge});
const fn=(name,params,blocks)=>({name,ret:'int',entry:'b0',params,blocks});
const doc=f=>({schema:'atto-index-scalar-cfg-v1',producer:'synthetic',unit:'test.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',functions:[f,fn('main',[],[block('b0',[c(0,42)],ret(0))])]});
const guard=doc(fn('guarded',['int'],[
 block('b0',[arg(0,0),c(1,0),bin(2,'bool','GreaterThanI64',0,1),c(3,1)],branch(2,edge('yes'),edge('no'))),
 block('yes',[bin(4,'int','CheckedSubtract',0,3)],ret(4)),
 block('no',[bin(5,'int','CheckedSubtract',0,3)],ret(5))
]));
const phi=doc(fn('guarded',['int'],[
 block('b0',[arg(0,0),c(1,0),bin(2,'bool','GreaterThanI64',0,1),c(3,1),c(4,'-9223372036854775808')],branch(2,edge('join',[3]),edge('join',[4]))),
 block('join',[bin(6,'int','CheckedSubtract',5,3)],ret(6),[{id:5,type:'int'}])
]));
const dead=structuredClone(guard);dead.functions[0].blocks[0].ops[2]={id:2,type:'bool',op:'ConstantBool',boolean:true};
const cycle=structuredClone(guard);cycle.functions[0].blocks[2].term=jump(edge('b0'));
const check=(d,expected,returns)=>{
 const m=buildPathSmt(d,'guarded'),out=run(solver,['-in','-smt2'],m.script),r=classifyPathSmt(m,out);
 assert.deepEqual(r.obligations.map(o=>o.result),expected);
 assert.deepEqual(r.normalReturns.map(o=>o.status),returns);
 assert.equal(r.check_elision,false);
 for(const bad of [out.slice(0,-1),out+'sat\n',out.replace('q0','q999')])assert.throws(()=>classifyPathSmt(m,bad));
 return m.queries.length;
};
let queries=check(guard,['model_safe','model_counterexample_possible'],['sat','sat']);
queries+=check(phi,['model_safe','model_counterexample_possible'],['sat','unsat']);
queries+=check(dead,['model_counterexample_possible','unreachable_normal_path'],['sat','unsat']);
assert.throws(()=>buildPathSmt(cycle,'guarded'),/cycle/);
const bad=structuredClone(phi);bad.functions[0].blocks[0].term.no.args=[];
assert.throws(()=>buildPathSmt(bad,'guarded'),/edge target\/arity/);
console.log('PATH_SMT_SYNTHETIC_EXECUTED models=3 queries='+queries+' rejection_controls=11 MODEL_ONLY');
if(rust){
 const root=mkdtempSync(join(tmpdir(),'atto-path-smt-'));
 try{
   for(const [name,guard] of [['normal','b > 0'],['reversed','0 < b']]){
     const source='pub fnc guarded(int a, int b): int { if ('+guard+') { return b - 1; } else { return b - 1; } }\npub fnc main(): int { return guarded(84, 43); }\n';
     const path=join(root,name+'.atto'),unit='src/'+name+'.atto';writeFileSync(path,source,{flag:'wx'});
     const raw=run(realpathSync(rust),['--index-cfg-v1',path,unit]);
     const d=JSON.parse(raw);assert.equal(d.producer,'atto-source.rs');assert.equal(d.unit,unit);assert.equal(d.source_sha256,hash(source));
     check(d,['model_safe','model_counterexample_possible'],['sat','sat']);
     console.log('PATH_SMT_COMPILER_CFG fixture='+name+' source_sha256='+hash(source)+' cfg_sha256='+hash(raw));
   }
   console.log('PATH_SMT_COMPILER_EXECUTED models=2 MODEL_ONLY');
 }finally{rmSync(root,{recursive:true,force:true});}
}

// Unreachable normal paths cannot regain satisfiability, but siblings may.
const prefix=doc(fn('guarded',['int'],[
 block('b0',[arg(0,0),c(1,1),bin(2,'int','CheckedAdd',0,1),c(3,0),bin(4,'bool','GreaterThanI64',2,3)],branch(4,edge('yes'),edge('no'))),
 block('yes',[bin(5,'int','CheckedSubtract',2,1)],ret(5)),
 block('no',[bin(6,'int','CheckedSubtract',2,1)],ret(6))
]));
const pm=buildPathSmt(prefix,'guarded');
const tr=(m,status)=>m.queries.flatMap((q,i)=>[q.label,status[i]]).join('\n')+'\n';
assert.equal(pm.queries.length,8);
for(const status of [
 ['unsat','unsat','sat','unsat','sat','unsat','unsat','unsat'],
 ['unsat','unknown','unknown','sat','unknown','unsat','unsat','unsat'],
 ['unsat','unsat','unknown','unknown','sat','unsat','unsat','unsat'],
 ['unsat','unsat','unsat','unsat','unsat','sat','unsat','sat'],
])assert.throws(()=>classifyPathSmt(pm,tr(pm,status)),/inconsistent path transcript/);
const sm=buildPathSmt(phi,'guarded');
const sibling=['unsat','unsat','unsat','sat','unsat','sat'];
assert.equal(classifyPathSmt(sm,tr(sm,sibling)).normalReturns[1].status,'sat');
assert.equal(classifyPathSmt(pm,tr(pm,['unsat','unknown','unknown','unknown','unknown','unknown','unknown','unknown'])).check_elision,false);
console.log('PATH_SCOPE_CONSISTENCY rejected=4 conservative_controls=2 MODEL_ONLY');
