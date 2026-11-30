import assert from 'node:assert/strict';
import {auditScalarCfg} from '../formal/gradual_scalar_audit.mjs';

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
