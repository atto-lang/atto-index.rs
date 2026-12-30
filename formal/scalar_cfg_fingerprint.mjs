import {createHash} from 'node:crypto';
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
const LIMIT=16*1024*1024;
const need=(ok,msg)=>{if(!ok)throw Error(msg)};
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const digest=material=>sha(JSON.stringify(material));
const pin=s=>typeof s==='string'&&/^[0-9a-f]{64}$/.test(s);
const label=s=>typeof s==='string'&&s.length>0&&s.length<=128&&!/[\p{Cc}\p{Cs}]/u.test(s);
const utf8=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true});

// A bounded JSON parser for this integer-only wire profile. Reject ambiguous
// duplicate members (including escaped keys) before the structural checker.
function parse(raw){
 const text=utf8.decode(raw);let i=0,nodes=0;
 const ws=()=>{while(i<text.length&&/[ \t\r\n]/.test(text[i]))i++};
 const string=()=>{
  need(text[i++]==='"','expected string');const start=i-1;
  while(i<text.length){const c=text[i++];if(c==='\\'){i++;continue}if(c==='"'){
   const value=JSON.parse(text.slice(start,i));need(!/\p{Cs}/u.test(value),'invalid Unicode scalar');return value;
  }}throw Error('unterminated string');
 };
 function value(depth){
  need(depth<=32&&++nodes<=500000,'JSON budget');ws();const c=text[i];
  if(c==='"')return string();
  if(c==='{'||c==='['){
   i++;const obj=c==='{'?Object.create(null):[],close=c==='{'?'}':']';ws();
   if(text[i]===close){i++;return obj}
   for(;;){ws();if(c==='{'){const k=string();need(!Object.hasOwn(obj,k),'duplicate JSON key');ws();need(text[i++]===':','expected colon');obj[k]=value(depth+1)}else obj.push(value(depth+1));
    ws();const sep=text[i++];if(sep===close)return obj;need(sep===',','expected comma');}
  }
  for(const [token,v] of [['true',true],['false',false],['null',null]])if(text.startsWith(token,i)){i+=token.length;return v}
  const m=/-?(?:0|[1-9][0-9]*)/y;m.lastIndex=i;const match=m.exec(text);
  need(match&&match[0].length<=16,'invalid integer token');i=m.lastIndex;
  const v=Number(match[0]);need(Number.isSafeInteger(v)&&!Object.is(v,-0),'noncanonical numeric ID');return v;
 }
 const doc=value(0);ws();need(i===text.length,'trailing JSON data');return doc;
}

// Structural alpha-normal form: deterministic entry-rooted BFS, true before
// false, then definition order within each block. Never sort operands or ops.
function canonicalFunction(fn){
 const map=new Map(fn.blocks.map(b=>[b.id,b])),order=[fn.entry],blocks=new Map([[fn.entry,0]]),values=new Map();
 const edges=t=>t.op==='return'?[]:t.op==='jump'?[t.edge]:[t.yes,t.no];
 for(let i=0;i<order.length;i++)for(const e of edges(map.get(order[i]).term))if(!blocks.has(e.target)){blocks.set(e.target,order.length);order.push(e.target)}
 for(const id of order){const b=map.get(id);for(const v of [...b.params,...b.ops])values.set(v.id,values.size)}
 const ref=id=>{need(values.has(id),'unknown definition');return values.get(id)};
 const edge=e=>[blocks.get(e.target),e.args.map(ref)];
 return [fn.name,fn.ret,fn.params,order.map(id=>{
  const b=map.get(id),t=b.term;
  const ops=b.ops.map(o=>{
   const row=[o.type,o.op];
   if(Object.hasOwn(o,'integer'))row.push(BigInt(o.integer).toString());
   if(Object.hasOwn(o,'boolean'))row.push(o.boolean);
   if(Object.hasOwn(o,'left'))row.push(ref(o.left));
   if(Object.hasOwn(o,'right'))row.push(ref(o.right));
   if(Object.hasOwn(o,'target'))row.push(o.target,o.args.map(ref));
   return row;
  });
  const term=t.op==='return'?['return',ref(t.value)]:t.op==='jump'?['jump',edge(t.edge)]:['branch',ref(t.condition),edge(t.yes),edge(t.no)];
  return [b.params.map(p=>p.type),ops,term];
 })];
}

export function fingerprintScalarCfg(raw,source,expected){
 need(Buffer.isBuffer(raw)&&Buffer.isBuffer(source)&&raw.length<=LIMIT&&source.length<=LIMIT,'input byte budget');
 need(expected&&Object.keys(expected).sort().join(',')==='producer,receipt_sha256,source_sha256,unit','exact pin inventory');
 need(pin(expected.receipt_sha256)&&pin(expected.source_sha256)&&label(expected.producer),'invalid pins');
 need(sha(raw)===expected.receipt_sha256&&sha(source)===expected.source_sha256,'input digest mismatch');utf8.decode(source);
 const doc=parse(raw);
 need(doc&&doc.producer===expected.producer&&doc.unit===expected.unit&&doc.source_sha256===expected.source_sha256,'CFG identity mismatch');
 const inventory=verifyScalarCfg(doc);
 const functions=doc.functions.map(canonicalFunction).sort((a,b)=>a[0]<b[0]?-1:a[0]>b[0]?1:0);
 const direct_calls=[];for(const f of functions){const targets=new Set();for(const b of f[3])for(const op of b[1])if(op[1]==='Call')targets.add(op[2]);for(const target of [...targets].sort())direct_calls.push([f[0],target])}
 return {schema:'atto-scalar-cfg-fingerprint-v1',unit:doc.unit,producer:doc.producer,source_sha256:expected.source_sha256,receipt_sha256:expected.receipt_sha256,
  implementation_projection_sha256:digest(['atto-normal-flow-scalar-ssa-module-v1',doc.unit,functions]),
  functions:Object.fromEntries(functions.map(f=>[f[0],digest(['atto-normal-flow-scalar-ssa-function-v1',doc.unit,f])])),direct_calls,inventory,
  source_lowering_verified:false,dependency_complete:false,manifest_eligible:false,can_reuse_analysis:false,can_skip_tests:false,merge_eligible:false};
}
