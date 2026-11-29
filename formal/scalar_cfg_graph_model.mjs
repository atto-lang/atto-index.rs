import {createHash} from 'node:crypto';
import assert from 'node:assert/strict';
import {fingerprintScalarCfg as fingerprint} from './scalar_cfg_fingerprint.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const source=Buffer.from('synthetic graph model');
const shapes=[['r'],...[0,1,2].map(x=>['j',x]),...[0,1,2].flatMap(x=>[0,1,2].map(y=>['b',x,y]))];
const permutations=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
function reachable(graph){const seen=new Set([0]),q=[0];for(let i=0;i<q.length;i++)for(const v of graph[q[i]].slice(1))if(!seen.has(v)){seen.add(v);q.push(v)}return seen.size===3}
// Independent exhaustive rooted ordered graph isomorphism: choose the
// lexicographically minimum material over both root-preserving labelings.
function oracle(graph){return [[0,1,2],[0,2,1]].map(p=>JSON.stringify(p.map(i=>[graph[i][0],...graph[i].slice(1).map(x=>p.indexOf(x))]))).sort()[0]}
function report(graph,p){
 const name=i=>'b'+p[i], edge=i=>({target:name(i),args:[]});
 const blocks=graph.map(([kind,a,b],i)=>({id:name(i),params:[],ops:i===0?[{id:0,type:'int',op:'ConstantI64',integer:'42'},{id:1,type:'bool',op:'ConstantBool',boolean:true}]:[],term:kind==='r'?{op:'return',value:0}:kind==='j'?{op:'jump',edge:edge(a)}:{op:'branch',condition:1,yes:edge(a),no:edge(b)}}));
 const doc={schema:'atto-index-scalar-cfg-v1',producer:'reference',unit:'src/graph.atto',source_sha256:sha(source),scope:'normal-flow-scalar-ssa',functions:[{name:'main',ret:'int',entry:name(0),params:[],blocks:p.map(i=>blocks[i])}]};
 const raw=Buffer.from(JSON.stringify(doc));return fingerprint(raw,source,{producer:doc.producer,unit:doc.unit,source_sha256:sha(source),receipt_sha256:sha(raw)}).implementation_projection_sha256;
}
let reachableGraphs=0,unreachableGraphs=0,checks=0;const byOracle=new Map(),byDigest=new Map();
for(const a of shapes)for(const b of shapes)for(const c of shapes){const graph=[a,b,c];if(!reachable(graph)){assert.throws(()=>report(graph,permutations[0]));unreachableGraphs++;continue}
 reachableGraphs++;const key=oracle(graph);for(const p of permutations){const digest=report(graph,p);if(byOracle.has(key))assert.equal(digest,byOracle.get(key));if(byDigest.has(digest))assert.equal(key,byDigest.get(digest));byOracle.set(key,digest);byDigest.set(digest,key);checks++}}
assert.equal(reachableGraphs+unreachableGraphs,2197);assert.equal(checks,reachableGraphs*6);assert.equal(byOracle.size,byDigest.size);
console.log(JSON.stringify({reachableGraphs,unreachableGraphs,checks,distinctRootedOrderedGraphs:byOracle.size}));
