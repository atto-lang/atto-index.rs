import {createHash} from 'node:crypto';
import {fingerprintScalarCfg} from './scalar_cfg_fingerprint.mjs';
const hash=x=>createHash('sha256').update(JSON.stringify(x)).digest('hex');
const need=(ok,msg)=>{if(!ok)throw Error(msg)};

// Closed module, <=65 functions. Mutual reachability partitions SCCs without
// recursive graph discovery. The condensation DAG is hashed callee-first.
export function transitiveScalarCfg(raw,source,expected){
 const report=fingerprintScalarCfg(raw,source,expected);
 const names=Object.keys(report.functions).sort(),adj=new Map(names.map(n=>[n,[]]));
 for(const [a,b] of report.direct_calls){need(adj.has(a)&&adj.has(b),'unknown graph endpoint');adj.get(a).push(b)}
 const reach=new Map(names.map(n=>{
  const seen=new Set([n]),q=[n];
  for(let i=0;i<q.length;i++)for(const t of adj.get(q[i]))if(!seen.has(t)){seen.add(t);q.push(t)}
  return [n,seen];
 }));
 const components=[],owner=new Map();
 for(const n of names){if(owner.has(n))continue;
  const members=names.filter(m=>reach.get(n).has(m)&&reach.get(m).has(n));
  for(const m of members){need(!owner.has(m),'overlapping SCC');owner.set(m,components.length)}
  components.push({members,internal:[],outgoing:[],children:new Set()});
 }
 for(const [a,b] of report.direct_calls){const i=owner.get(a),j=owner.get(b),c=components[i];
  if(i===j)c.internal.push([a,b]);else{c.outgoing.push([a,b,j]);c.children.add(j)}
 }
 const hashes=new Map();
 while(hashes.size<components.length){let progress=false;
  for(let i=0;i<components.length;i++){if(hashes.has(i))continue;const c=components[i];
   if([...c.children].some(j=>!hashes.has(j)))continue;
   hashes.set(i,hash(['atto-scalar-cfg-scc-v1',report.unit,c.members.map(n=>[n,report.functions[n]]),c.internal,c.outgoing.map(([a,b,j])=>[a,b,hashes.get(j)])]));progress=true;
  }need(progress,'cyclic condensation');
 }
 const transitive=Object.fromEntries(names.map(n=>[n,hash(['atto-scalar-cfg-transitive-function-v1',report.unit,n,hashes.get(owner.get(n))])]));
 return {...report,schema:'atto-scalar-cfg-transitive-v1',transitive_functions:transitive,
  components:components.map((c,i)=>({members:c.members,recursive:c.members.length>1||c.internal.some(([a,b])=>a===b),sha256:hashes.get(i)})),
  transitive_module_sha256:hash(['atto-scalar-cfg-transitive-module-v1',report.unit,names.map(n=>[n,transitive[n]])])};
}
