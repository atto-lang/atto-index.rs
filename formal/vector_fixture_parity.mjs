// Independent source-bound fixture parity gate, not native compiler execution.
import {readFileSync} from "node:fs";
import {createHash} from "node:crypto";
function audit(fixtures,sha){
 const require=(ok,msg)=>{if(!ok)throw Error(msg)};
 function projection(raw,source,path,producer){
  const [header,...rows]=raw.trim().split("\n").map(JSON.parse);
  require(header.kind==="unit"&&header.schema==="atto-index-facts-v1"&&header.unit===path&&header.source_sha256===sha(source)&&header.compiler===producer&&header.outcome==="accepted"&&header.diagnostic===null,"source or producer receipt mismatch");
  const functions=new Map,params=new Map,calls=new Set;
  let omitted=0;
  for(const row of rows){
   if(row.kind==="function"){
    require(typeof row.id==="string"&&row.id.length>0&&!functions.has(row.id)&&Number.isInteger(row.arity)&&row.arity>=0&&row.arity<=1024&&typeof row.suspends==="boolean","invalid function");
    require([row.qname,row.owner,row.ret].every(v=>typeof v==="string"&&v.length>0),"invalid declaration");
    functions.set(row.id,row);params.set(row.id,new Map);
   }else if(row.kind==="binding"&&row.role==="param"){
    const bucket=params.get(row.fn),fn=functions.get(row.fn);
    require(bucket&&Number.isInteger(row.param_index)&&row.param_index>=0&&row.param_index<fn.arity&&!bucket.has(row.param_index)&&typeof row.mutable==="boolean"&&typeof row.name==="string"&&typeof row.type==="string","invalid parameter");
    bucket.set(row.param_index,[row.name,row.type,row.mutable]);
   }
  }
  for(const row of rows.filter(x=>x.kind==="call")){
   require(functions.has(row.fn)&&["call","builtin","spawn","send"].includes(row.call_kind)&&["EXACT","MAY","UNKNOWN"].includes(row.certainty),"invalid call");
   if(row.call_kind==="call"&&row.certainty==="EXACT"&&row.fn!==row.callee&&functions.has(row.callee)&&!row.callee.includes("::")&&!row.callee.startsWith("builtin:"))calls.add(JSON.stringify([row.fn,row.callee]));else omitted++;
  }
  const decls=[...functions].sort(([a],[b])=>a<b?-1:a>b?1:0).map(([id,row])=>{
   const bucket=params.get(id);require(bucket.size===row.arity,"incomplete parameter inventory");
   const ordered=Array.from({length:row.arity},(_,i)=>{require(bucket.has(i),"missing ordinal");return bucket.get(i)});
   return [id,sha(JSON.stringify(["atto-declaration-embedding-v1",row.qname,row.owner,row.ret,row.suspends,ordered]))];
  });
  return {decls,calls:[...calls].sort(),omitted};
 }
 let streams=0,declarations=0,calls=0,negative=0,omitted=0;const details=[];
 function reject(fn){try{fn()}catch(e){negative++;return}throw Error("negative control accepted");}
 for(const {name,source,rust,java} of fixtures){
  const path=`src/${name}.atto`;
  const a=projection(rust,source,path,"atto-source.rs"),b=projection(java,source,path,"atto-source.java");
  require(JSON.stringify(a)===JSON.stringify(b),"fixture parity mismatch "+name);
  declarations+=a.decls.length;calls+=a.calls.length;omitted+=a.omitted;streams+=2;
  for(const [raw,producer] of [[rust,"atto-source.rs"],[java,"atto-source.java"]]){
   reject(()=>projection(raw,source+" ",path,producer));
   reject(()=>projection(raw,source,path+".other",producer));
   reject(()=>projection(raw,source,path,producer+".other"));
   const rows=raw.trim().split("\n").map(JSON.parse),idx=rows.findIndex(x=>x.kind==="binding"&&x.role==="param");
   require(idx>0,"fixture missing parameter negative control");
   rows.splice(idx,1);
   reject(()=>projection(rows.map(JSON.stringify).join("\n"),source,path,producer));
  }
  details.push({name,declarations:a.decls.length,calls:a.calls.length,omitted:a.omitted});
 }
 require(streams===10&&declarations===16&&calls===11&&negative===40&&omitted===2,"unexpected fixture inventory");
 return {streams,declarations,calls,omitted,negative,details};
}
function readUtf8(name){
 const bytes=readFileSync(new URL(name,import.meta.url));
 const text=bytes.toString("utf8");
 if(!Buffer.from(text,"utf8").equals(bytes))throw Error("non-lossless fixture UTF-8: "+name);
 return text;
}
const fixtures=["bools","chain","nested","pay","reassign"].map(name=>({name,source:readUtf8(`../tests/parity/${name}.atto`),rust:readUtf8(`../tests/parity/${name}.rs.jsonl`),java:readUtf8(`../tests/parity/${name}.java.jsonl`)}));
console.log(JSON.stringify(audit(fixtures,s=>createHash("sha256").update(s,"utf8").digest("hex"))));
