import {evaluateScalarCfg} from "./scalar_cfg_execute.mjs";
// Qualification of trusted, separately collected observations, NOT signature
// authentication. A source/guest digest copied from an untrusted receipt is
// not an independent observation.
export function qualifyScalarMatrix(plan, rows) {
 const need=(x,m)=>{if(!x)throw Error(m)};
 const fields=(o,ks)=>need(o&&typeof o==="object"&&!Array.isArray(o)&&Object.keys(o).length===ks.length&&ks.every(k=>Object.hasOwn(o,k)),"fields");
 const hex=(s,n)=>typeof s==="string"&&s.length===n&&/^[0-9a-f]+$/.test(s);
 const str=s=>typeof s==="string"&&s.length>0&&s.length<=256&&!/[\x00-\x1f\x7f]/.test(s);
 const id=s=>typeof s==="string"&&/^[1-9][0-9]{0,19}$/.test(s);
 const integer=s=>typeof s==="string"&&/^(0|-?[1-9][0-9]{0,18})$/.test(s)&&BigInt(s)>=-(1n<<63n)&&BigInt(s)<(1n<<63n);
 fields(plan,["schema","fixtures","backends"]);
 need(plan.schema==="atto-scalar-qualification-plan-v1","schema");
 need(Array.isArray(plan.fixtures)&&plan.fixtures.length>0&&plan.fixtures.length<=64&&Array.isArray(plan.backends)&&plan.backends.length>0&&plan.backends.length<=16,"matrix budget");
 const fixtures=new Map(),backends=new Map();
 for(const f of plan.fixtures){
  fields(f,["unit","source_sha256","expected"]);
  need(str(f.unit)&&hex(f.source_sha256,64)&&integer(f.expected)&&!fixtures.has(f.unit),"fixture");
  fixtures.set(f.unit,f);
 }
 for(const b of plan.backends){
  fields(b,["producer","compiler_sha","tree_sha","run_id","job_id","mode","artifacts"]);
  need(str(b.producer)&&hex(b.compiler_sha,40)&&hex(b.tree_sha,40)&&id(b.run_id)&&id(b.job_id)&&!backends.has(b.producer),"backend");
  need(["wasm-return","native-stdout-i64","native-exit-status","jvm-return"].includes(b.mode),"execution mode");
  need(Array.isArray(b.artifacts)&&b.artifacts.length===fixtures.size,"artifact inventory");
  const artifacts=new Map();
  for(const a of b.artifacts){
   fields(a,["unit","guest_sha256"]);need(fixtures.has(a.unit)&&!artifacts.has(a.unit)&&hex(a.guest_sha256,64),"artifact identity");artifacts.set(a.unit,a.guest_sha256);
  }
  backends.set(b.producer,{...b,artifacts});
 }
 need(Array.isArray(rows)&&rows.length===fixtures.size*backends.size,"incomplete or extra matrix");
 const seen=new Map([...backends.keys()].map(k=>[k,new Set()]));
 const results=[];
 for(const r of rows){
  fields(r,["producer","compiler_sha","tree_sha","run_id","job_id","mode","unit","source_sha256","guest_sha256","guest_value","receipt"]);
  const b=backends.get(r.producer),f=fixtures.get(r.unit);
  need(b&&f&&!seen.get(r.producer).has(r.unit),"unknown or duplicate matrix cell");
  seen.get(r.producer).add(r.unit);
  for(const k of ["compiler_sha","tree_sha","run_id","job_id","mode"])need(r[k]===b[k],"backend observation "+k);
  need(r.source_sha256===f.source_sha256&&r.guest_sha256===b.artifacts.get(r.unit),"source/artifact observation identity");
  need(integer(r.guest_value)&&r.guest_value===f.expected,"observed guest mismatch");
  if(r.mode==="native-exit-status")need(BigInt(r.guest_value)>=0n&&BigInt(r.guest_value)<=255n,"exit status cannot attest full i64");
  need(typeof r.receipt==="string"&&r.receipt.length<=1048576,"receipt budget");
  const cfg=JSON.parse(r.receipt);
  need(cfg.producer===r.producer&&cfg.unit===r.unit&&cfg.source_sha256===r.source_sha256,"receipt identity");
  const actual=evaluateScalarCfg(cfg);
  need(actual.outcome==="returned"&&actual.value===f.expected,"independent evaluator mismatch or inconclusive");
  results.push({producer:r.producer,unit:r.unit,mode:r.mode,value:actual.value,guest_sha256:r.guest_sha256});
 }
 return {verdict:"qualified",scope:"trusted_observations_normal_flow_scalar_only",fixtures:fixtures.size,backends:backends.size,cells:results};
}
