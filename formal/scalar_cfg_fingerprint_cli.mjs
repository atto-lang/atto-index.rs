import {openSync, closeSync, fstatSync, readSync, constants} from 'node:fs';
import {fingerprintScalarCfg} from './scalar_cfg_fingerprint.mjs';
import {transitiveScalarCfg} from './scalar_cfg_transitive.mjs';
const LIMIT=16*1024*1024;
function read(path){
 const fd=openSync(path,constants.O_RDONLY|constants.O_NONBLOCK|(constants.O_NOFOLLOW??0));
 try{
  const st=fstatSync(fd);if(!st.isFile()||st.size>LIMIT)throw Error('regular bounded file required');
  const data=Buffer.alloc(st.size+1);let used=0;
  while(used<data.length){const n=readSync(fd,data,used,data.length-used,null);if(!n)break;used+=n}
  if(used!==st.size)throw Error('input length changed');return data.subarray(0,used);
 }finally{closeSync(fd)}
}
try{
 const args=process.argv.slice(2);
 const transitive=args[0]==='--transitive';if(transitive)args.shift();
 if(args.length!==6)throw Error('usage: scalar_cfg_fingerprint_cli.mjs [--transitive] CFG SOURCE UNIT PRODUCER RECEIPT_SHA256 SOURCE_SHA256');
 const [cfg,source,unit,producer,receipt_sha256,source_sha256]=args;
 const report=(transitive?transitiveScalarCfg:fingerprintScalarCfg)(read(cfg),read(source),{unit,producer,receipt_sha256,source_sha256});
 console.log(JSON.stringify(report));
}catch(err){console.error(String(err.message??err));process.exitCode=1}
