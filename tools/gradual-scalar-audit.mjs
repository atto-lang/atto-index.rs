#!/usr/bin/env node
// Report-only consumer for real producer receipts. Source hash agreement does
// not authenticate a producer or establish correspondence to emitted code.
import {openSync, closeSync, readSync, fstatSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {auditScalarCfg, compareRustAudit} from '../formal/gradual_scalar_audit.mjs';

const limit=1048576;
function boundedRead(path){
 const fd=openSync(path,'r');
 try{
   const st=fstatSync(fd);if(!st.isFile()||st.size>limit)throw Error('input size or type');
   const buf=Buffer.alloc(limit+1);let n=0;
   while(n<buf.length){const k=readSync(fd,buf,n,buf.length-n,null);if(!k)break;n+=k;}
   if(n>limit)throw Error('input size');
   return buf.subarray(0,n);
 }finally{closeSync(fd);}
}
const digest=b=>createHash('sha256').update(b).digest('hex');
try {
 const args=process.argv.slice(2);
 const compare=args[0]==='--compare-rust';
 if(compare)args.shift();
 if(args.length!==(compare?5:3))throw Error('usage: node tools/gradual-scalar-audit.mjs [--compare-rust] CFG.json SOURCE.atto CALLABLE [RUST-REPORT.json GUEST.wasm]');
 const [cfgPath,srcPath,selected,reportPath,guestPath]=args;
 const raw=boundedRead(cfgPath),src=boundedRead(srcPath);
 const decode=b=>JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(b));
 const doc=decode(raw);
 if(doc.source_sha256!==digest(src))throw Error('source digest mismatch');
 if(compare){
   // attoc emits exactly one LF after its compact CFG. Its report hashes
   // the underlying compact payload, not the transport delimiter.
   if(raw.length<2||raw[raw.length-1]!==10||raw[raw.length-2]!==125)
     throw Error('Rust CFG transport delimiter');
   const report=decode(boundedRead(reportPath)),guest=boundedRead(guestPath);
   if(guest.length<8||!guest.subarray(0,8).equals(Buffer.from([0,97,115,109,1,0,0,0])))
     throw Error('expected Wasm artifact');
   const identities={source:digest(src),cfg:digest(raw.subarray(0,-1)),guest:digest(guest)};
   const comparison=compareRustAudit(doc,selected,report,identities);
   console.log(JSON.stringify({schema:'atto-gradual-scalar-model-comparison-v1',producer:doc.producer,
     unit:doc.unit,callable:selected,source_sha256:identities.source,cfg_sha256:identities.cfg,
     raw_cfg_sha256:digest(raw),guest_sha256:identities.guest,...comparison}));
 } else {
   const analysis=auditScalarCfg(doc,selected);
   console.log(JSON.stringify({schema:'atto-gradual-scalar-cfg-audit-v1',producer:doc.producer,unit:doc.unit,source_sha256:digest(src),raw_cfg_sha256:digest(raw),callable:selected,policy:'audit_only',evidence:'structural_model_only',analysis}));
 }
} catch(e) {
 console.error('E_GRADUAL_CFG_AUDIT: '+e.message);
 process.exitCode=1;
}
