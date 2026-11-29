// Finite reference contract, not a proof of the Rust implementation.
function model(){
const H=["missing","correct","other","duplicate"],O=["missing","correct","other","null","duplicate"],A=["missing","correct","other","duplicate"],M=["missing","json","other","duplicate"],methods=["GET","HEAD","POST","OPTIONS"],paths=["asset","schema","query","unknown"];
function implementation(h,o,a,m,method,path,extra,mut=""){
 if(mut!=="host"&&h!=="correct")return false;
 if(mut!=="uri"&&extra)return false;
 if(mut!=="origin"&&o!=="missing"&&o!=="correct")return false;
 const api=path==="schema"||path==="query";
 if(api){
  if(mut!=="origin"&&method==="POST"&&o!=="correct")return false;
  if(mut!=="auth"&&a!=="correct")return false;
  if(mut!=="media"&&method==="POST"&&m!=="json")return false;
 }
 return (path==="asset"||path==="schema")?(method==="GET"||method==="HEAD"):path==="query"&&method==="POST";
}
function oracle(h,o,a,m,method,path,extra){
 const validLocal=h==="correct"&&!extra;
 if(!validLocal)return false;
 const localOrAbsent=o==="correct"||o==="missing";
 if(path==="asset")return localOrAbsent&&["GET","HEAD"].includes(method);
 if(path==="schema")return localOrAbsent&&a==="correct"&&["GET","HEAD"].includes(method);
 if(path==="query")return o==="correct"&&a==="correct"&&m==="json"&&method==="POST";
 return false;
}
let cases=0,mutants={host:0,uri:0,origin:0,auth:0,media:0};
for(const h of H)for(const o of O)for(const a of A)for(const m of M)for(const method of methods)for(const path of paths)for(const extra of [false,true]){
 const args=[h,o,a,m,method,path,extra];const expected=oracle(...args);if(implementation(...args)!==expected)throw Error("admission mismatch");cases++;
 for(const key of Object.keys(mutants))if(implementation(...args,key)!==expected)mutants[key]++;
}
for(const v of Object.values(mutants))if(!v)throw Error("undetected mutation");
const events=["start","timeout","disconnect","finish","idle"];
function trace(seq,mut=""){
 let live=0,permit=1;
 for(const ev of seq){
  if(ev==="start"&&permit>0){live++;permit--;}
  if(ev==="finish"&&live>0){live--;permit=1;}
  if((ev==="timeout"&&mut==="timeout")||(ev==="disconnect"&&mut==="disconnect"))permit=1;
  if(live>1||permit+live!==1)return false;
 }
 return true;
}
let traces=0,workerMutants={timeout:0,disconnect:0};
function enumerate(seq){
 if(seq.length===6){traces++;if(!trace(seq))throw Error("worker invariant");for(const k of Object.keys(workerMutants))if(!trace(seq,k))workerMutants[k]++;return;}
 for(const e of events)enumerate([...seq,e]);
}
enumerate([]);for(const v of Object.values(workerMutants))if(!v)throw Error("undetected worker mutation");
return {cases,mutants,traces,workerMutants};
}
console.log(JSON.stringify(model()));
