import {createHash} from 'node:crypto';
import assert from 'node:assert/strict';
import {fingerprintScalarCfg as fingerprint} from './scalar_cfg_fingerprint.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const source=Buffer.from('fnc main(): int { return 42; }\n');
const fixture=()=>({schema:'atto-index-scalar-cfg-v1',producer:'atto-source.net',unit:'src/日本.atto',source_sha256:sha(source),scope:'normal-flow-scalar-ssa',functions:[
 {name:'choose',ret:'int',entry:'start',params:['bool','int','int'],blocks:[
  {id:'start',params:[],ops:[{id:0,type:'bool',op:'Argument',integer:'0'},{id:1,type:'int',op:'Argument',integer:'1'},{id:2,type:'int',op:'Argument',integer:'2'}],term:{op:'branch',condition:0,yes:{target:'left',args:[]},no:{target:'right',args:[]}}},
  {id:'left',params:[],ops:[{id:3,type:'int',op:'CheckedSubtract',left:1,right:2}],term:{op:'jump',edge:{target:'join',args:[3]}}},
  {id:'right',params:[],ops:[],term:{op:'jump',edge:{target:'join',args:[2]}}},
  {id:'join',params:[{id:4,type:'int'}],ops:[],term:{op:'return',value:4}}]},
 {name:'main',ret:'int',entry:'start',params:[],blocks:[{id:'start',params:[],ops:[{id:0,type:'bool',op:'ConstantBool',boolean:true},{id:1,type:'int',op:'ConstantI64',integer:'21'},{id:2,type:'int',op:'ConstantI64',integer:'3'},{id:3,type:'int',op:'Call',target:'choose',args:[0,1,2]}],term:{op:'return',value:3}}]}]});
const run=(doc,raw=Buffer.from(JSON.stringify(doc)),pins={})=>fingerprint(raw,source,{producer:doc.producer,unit:doc.unit,receipt_sha256:sha(raw),source_sha256:sha(source),...pins});
function* perms(xs){if(!xs.length){yield [];return}for(let i=0;i<xs.length;i++)for(const rest of perms(xs.filter((_,j)=>j!==i)))yield [xs[i],...rest]}
const base=run(fixture());let count=0;
for(const bp of perms([0,1,2,3]))for(const vp of perms([0,1,2,3,4]))for(const flip of [false,true]){
 const d=fixture(),f=d.functions[0], names=new Map(f.blocks.map((b,i)=>[b.id,'b'+bp[i]]));
 f.entry=names.get(f.entry);
 for(const b of f.blocks){b.id=names.get(b.id);for(const v of [...b.params,...b.ops]){v.id=vp[v.id];for(const k of ['left','right'])if(Object.hasOwn(v,k))v[k]=vp[v[k]]}const t=b.term;if(t.op==='return')t.value=vp[t.value];if(t.op==='branch')t.condition=vp[t.condition];for(const e of t.op==='return'?[]:t.op==='jump'?[t.edge]:[t.yes,t.no]){e.target=names.get(e.target);e.args=e.args.map(i=>vp[i])}}
 f.blocks=bp.map(i=>f.blocks[i]);if(flip)d.functions.reverse();const r=run(d);assert.equal(r.implementation_projection_sha256,base.implementation_projection_sha256);assert.deepEqual(r.functions,base.functions);count++;
}
assert.equal(count,5760);assert.deepEqual(base.direct_calls,[['main','choose']]);
let mutations=0;for(const change of [d=>d.functions[1].blocks[0].ops[1].integer='22',d=>d.functions[1].blocks[0].ops[0].boolean=false,d=>d.functions[0].blocks[1].ops[0].op='CheckedAdd',d=>{const op=d.functions[0].blocks[1].ops[0];[op.left,op.right]=[op.right,op.left]},d=>{const t=d.functions[0].blocks[0].term;[t.yes,t.no]=[t.no,t.yes]},d=>d.functions[0].blocks[2].term.edge.args=[1],d=>d.functions[1].blocks[0].ops[3].args=[0,2,1]]){const d=fixture();change(d);assert.notEqual(run(d).implementation_projection_sha256,base.implementation_projection_sha256);mutations++}
const doc=fixture(),raw=Buffer.from(JSON.stringify(doc));let negatives=0;
for(const bytes of [Buffer.from(raw.toString().replace('"producer":','"producer":"fake","producer":')),Buffer.from(raw.toString().replace('"id":0','"id":0.0')),Buffer.from(raw.toString().replace('"id":0','"id":-0')),Buffer.concat([raw,Buffer.from('x')]),Buffer.from(raw.toString().replace('"unit":','"\\u0075nit":"fake","unit":')),Buffer.concat([Buffer.from([0xff]),raw])]){assert.throws(()=>run(doc,bytes));negatives++}
for(const pins of [{producer:'other'},{unit:'other'},{receipt_sha256:'0'.repeat(64)},{source_sha256:'0'.repeat(64)}]){assert.throws(()=>run(doc,raw,pins));negatives++}
for(const change of [d=>d.functions[0].blocks[1].ops[0].left=3,d=>d.functions[0].blocks[2].term.edge.args=[3],d=>d.functions[1].blocks[0].ops[3].target='missing']){const d=fixture();change(d);assert.throws(()=>run(d));negatives++}
for(const k of ['source_lowering_verified','dependency_complete','manifest_eligible','can_reuse_analysis','can_skip_tests','merge_eligible'])assert.equal(base[k],false);
console.log(JSON.stringify({renamings:count,mutations,negatives,projection:base.implementation_projection_sha256}));
