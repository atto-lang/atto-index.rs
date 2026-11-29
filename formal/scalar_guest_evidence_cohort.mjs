import {evaluateScalarCfg} from "./scalar_cfg_execute.mjs";
// Match independently expected source identity/result and exact producer set
// to observed guest receipts. Digests and results must be supplied by a trusted
// runner; this pure checker does not authenticate logs or read artifacts.
export function verifyScalarGuestCohort(expected,observations){
 const need=(p,m)=>{if(!p)throw Error(m)};
 const fields=(o,keys)=>{need(o&&typeof o==="object"&&!Array.isArray(o)&&Object.keys(o).length===keys.length&&keys.every(k=>Object.hasOwn(o,k)),"unexpected or missing field")};
 const digest=s=>typeof s==="string"&&/^[0-9a-f]{64}$/.test(s);
 const integer=s=>typeof s==="string"&&/^(0|-?[1-9][0-9]*)$/.test(s)&&s.length<=20&&BigInt(s)>=-(1n<<63n)&&BigInt(s)<(1n<<63n);
 fields(expected,["source_sha256","value","producers"]);
 need(digest(expected.source_sha256)&&integer(expected.value),"expected source/result");
 need(Array.isArray(expected.producers)&&expected.producers.length>0&&expected.producers.length<=16,"producer inventory");
 const required=new Map();
 for(const p of expected.producers){
  fields(p,["producer","unit","mode"]);
  need(typeof p.producer==="string"&&p.producer.length>0&&p.producer.length<=128&&!required.has(p.producer)&&typeof p.unit==="string"&&p.unit.length>0&&["signed-i64","exit-u8"].includes(p.mode),"producer identity/mode");
  if(p.mode==="exit-u8")need(BigInt(expected.value)>=0n&&BigInt(expected.value)<=255n,"exit status cannot establish full i64 result");
  required.set(p.producer,p);
 }
 need(Array.isArray(observations)&&observations.length===required.size,"observation inventory");
 const seen=new Set(),results=[];
 for(const o of observations){
  fields(o,["receipt","source_sha256","guest_sha256","mode","value"]);
  const d=o.receipt,p=required.get(d?.producer);
  need(p&&!seen.has(d.producer),"unexpected or duplicate producer");
  seen.add(d.producer);
  need(d.unit===p.unit&&d.source_sha256===expected.source_sha256&&o.source_sha256===expected.source_sha256,"source/receipt identity");
  need(digest(o.guest_sha256)&&o.mode===p.mode&&integer(o.value)&&o.value===expected.value,"guest identity/result");
  const result=evaluateScalarCfg(d);
  need(result.outcome==="returned"&&result.value===expected.value,"independent CFG evaluation mismatch or inconclusive");
  results.push({producer:d.producer,unit:d.unit,guest_sha256:o.guest_sha256,mode:o.mode,value:result.value});
 }
 return {scope:"same-source-observed-scalar-result",source_sha256:expected.source_sha256,value:expected.value,producers:results.sort((a,b)=>a.producer<b.producer?-1:a.producer>b.producer?1:0)};
}
