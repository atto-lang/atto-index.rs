// Byte identity only. The expected pins must be obtained independently.
// Matching hashes do not attest compiler execution or source lowering.
import {createHash} from 'node:crypto';
import {TextDecoder} from 'node:util';
const need=(ok,msg)=>{if(!ok)throw Error(msg)};
const digest=s=>typeof s==='string'&&/^[0-9a-f]{64}(?![\s\S])/.test(s);
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const MAX_BYTES=1048576;
function snapshot(bytes){
 need(bytes instanceof Uint8Array&&bytes.byteLength>0&&bytes.byteLength<=MAX_BYTES,'byte budget/type');
 return Buffer.from(bytes);
}
export function bindScalarCfgBytes(sourceBytes,cfgBytes,pins){
 need(pins&&digest(pins.source_sha256)&&digest(pins.cfg_sha256)&&
  typeof pins.unit==='string'&&typeof pins.producer==='string','missing independent pins');
 const source=snapshot(sourceBytes),cfg=snapshot(cfgBytes);
 const sourceHash=sha(source),cfgHash=sha(cfg);
 need(sourceHash===pins.source_sha256&&cfgHash===pins.cfg_sha256,'byte digest mismatch');
 const decoder=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true});
 decoder.decode(source); // reject invalid UTF-8, without normalizing bytes
 const wire=decoder.decode(cfg);
 const body=wire.endsWith('\n')?wire.slice(0,-1):wire;
 const doc=JSON.parse(body);
 // Strict compact receipt format: rejects duplicate keys, BOM, ambiguous
 // number spellings, alternate escaping and trailing noncanonical bytes.
 need(JSON.stringify(doc)===body,'noncanonical CFG receipt');
 need(doc&&doc.schema==='atto-index-scalar-cfg-v1'&&doc.scope==='normal-flow-scalar-ssa'&&
  doc.unit===pins.unit&&doc.producer===pins.producer&&doc.source_sha256===sourceHash,'CFG identity mismatch');
 return {doc,identity:{source_sha256:sourceHash,cfg_sha256:cfgHash,unit:doc.unit,
  declared_producer:doc.producer,producer_attested:false,source_lowering_verified:false,
  check_elision_authorized:false}};
}
