import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {transitiveScalarCfg as run} from './scalar_cfg_transitive.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const source=Buffer.from('synthetic closed scalar graph'),names=['a','b','main'],unit='src/graph.atto';
function graph(mask,changed=-1,reverse=false){
 const functions=names.map((name,i)=>{const ops=[{id:0,type:'int',op:'ConstantI64',integer:i===changed?'43':'42'}];
  for(let j=0;j<3;j++)if(mask&(1<<(3*i+j)))ops.push({id:ops.length,type:'int',op:'Call',target:names[j],args:[]});
  return {name,ret:'int',entry:'entry',params:[],blocks:[{id:'entry',params:[],ops,term:{op:'return',value:ops.length-1}}]};
 });if(reverse)functions.reverse();
 const doc={schema:'atto-index-scalar-cfg-v1',producer:'reference',unit,source_sha256:sha(source),scope:'normal-flow-scalar-ssa',functions};
 const raw=Buffer.from(JSON.stringify(doc));return run(raw,source,{producer:'reference',unit,source_sha256:sha(source),receipt_sha256:sha(raw)});
}
// Independent Floyd-Warshall oracle (not the production per-root BFS).
function closure(mask){const r=Array.from({length:3},(_,i)=>Array.from({length:3},(_,j)=>i===j||Boolean(mask&(1<<(3*i+j)))));
 for(let k=0;k<3;k++)for(let i=0;i<3;i++)for(let j=0;j<3;j++)r[i][j]||=r[i][k]&&r[k][j];return r;
}
const reports=Array.from({length:512},(_,m)=>graph(m));let literalChecks=0,edgeChecks=0,partitions=0,orderChecks=0;
for(let m=0;m<512;m++){
 const base=reports[m],r=closure(m),groups=base.components.map(c=>c.members);
 assert.deepEqual(graph(m,-1,true).transitive_functions,base.transitive_functions);orderChecks++;
 for(let i=0;i<3;i++)for(let j=0;j<3;j++){assert.equal(groups.some(g=>g.includes(names[i])&&g.includes(names[j])),r[i][j]&&r[j][i]);partitions++}
 for(let changed=0;changed<3;changed++){const next=graph(m,changed);for(let i=0;i<3;i++){
  assert.equal(next.transitive_functions[names[i]]!==base.transitive_functions[names[i]],r[i][changed]);literalChecks++;
 }}
 for(let bit=0;bit<9;bit++){const next=reports[m^(1<<bit)],owner=Math.floor(bit/3);for(let i=0;i<3;i++){
  assert.equal(next.transitive_functions[names[i]]!==base.transitive_functions[names[i]],r[i][owner]);edgeChecks++;
 }}
 for(const k of ['source_lowering_verified','dependency_complete','manifest_eligible','can_reuse_analysis','can_skip_tests','merge_eligible'])assert.equal(base[k],false);
}
console.log(JSON.stringify({graphs:512,partitions,orderChecks,literalChecks,edgeChecks}));
