#!/usr/bin/env node
// Report-only consumer for real producer receipts. Source hash agreement does
// not authenticate a producer or establish correspondence to emitted code.
import {openSync, closeSync, readSync, fstatSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {auditScalarCfg} from '../formal/gradual_scalar_audit.mjs';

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
 if(process.argv.length!==5)throw Error('usage: node tools/gradual-scalar-audit.mjs CFG.json SOURCE.atto CALLABLE');
 const [cfgPath,srcPath,selected]=process.argv.slice(2);
 const raw=boundedRead(cfgPath),src=boundedRead(srcPath);
 const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw));
 if(doc.source_sha256!==digest(src))throw Error('source digest mismatch');
 const analysis=auditScalarCfg(doc,selected);
 console.log(JSON.stringify({schema:'atto-gradual-scalar-cfg-audit-v1',producer:doc.producer,unit:doc.unit,source_sha256:digest(src),raw_cfg_sha256:digest(raw),callable:selected,policy:'audit_only',evidence:'structural_model_only',analysis}));
} catch(e) {
 console.error('E_GRADUAL_CFG_AUDIT: '+e.message);
 process.exitCode=1;
}
