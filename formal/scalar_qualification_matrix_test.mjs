import {qualifyScalarMatrix} from "./scalar_qualification_matrix.mjs";
const sha="a".repeat(64),artifact="b".repeat(64);
const fixture={unit:"src/main.atto",source_sha256:sha,expected:"42"};
const backend={producer:"atto-source.rs",compiler_sha:"c".repeat(40),tree_sha:"d".repeat(40),run_id:"123",job_id:"456",mode:"wasm-return",artifacts:[{unit:fixture.unit,guest_sha256:artifact}]};
const plan={schema:"atto-scalar-qualification-plan-v1",fixtures:[fixture],backends:[backend]};
const cfg={schema:"atto-index-scalar-cfg-v1",producer:backend.producer,unit:fixture.unit,source_sha256:sha,scope:"normal-flow-scalar-ssa",functions:[{name:"main",ret:"int",entry:"b",params:[],blocks:[{id:"b",params:[],ops:[{id:0,op:"ConstantI64",type:"int",integer:"42"}],term:{op:"return",value:0}}]}]};
const row={producer:backend.producer,compiler_sha:backend.compiler_sha,tree_sha:backend.tree_sha,run_id:backend.run_id,job_id:backend.job_id,mode:backend.mode,unit:fixture.unit,source_sha256:sha,guest_sha256:artifact,guest_value:"42",receipt:JSON.stringify(cfg)};
const clone=x=>JSON.parse(JSON.stringify(x));
let failures=0;
function deny(mutate){
 const p=clone(plan),rows=[clone(row)];mutate(p,rows);
 let rejected=false;try{qualifyScalarMatrix(p,rows)}catch{rejected=true}
 if(!rejected)throw Error("mutation accepted "+failures);failures++;
}
if(qualifyScalarMatrix(plan,[row]).cells.length!==1)throw Error("positive");
for(const k of ["producer","compiler_sha","tree_sha","run_id","job_id","mode","unit","source_sha256","guest_sha256","guest_value"])deny((p,r)=>{r[0][k]="wrong"});
deny((p,r)=>r.pop());deny((p,r)=>r.push(clone(r[0])));
deny((p,r)=>{p.backends.push({...clone(p.backends[0]),producer:"atto-source.net"});r.push(clone(r[0]))});
for(const k of ["producer","unit","source_sha256"])deny((p,r)=>{const c=JSON.parse(r[0].receipt);c[k]="wrong";r[0].receipt=JSON.stringify(c)});
deny((p,r)=>{const c=JSON.parse(r[0].receipt);c.functions[0].blocks[0].ops[0].integer="41";r[0].receipt=JSON.stringify(c)});
deny((p,r)=>{const c=JSON.parse(r[0].receipt);c.functions[0].blocks[0].term={op:"jump",edge:{target:"b",args:[]}};r[0].receipt=JSON.stringify(c)});
deny((p,r)=>{p.fixtures[0].expected="256";p.backends[0].mode=r[0].mode="native-exit-status";r[0].guest_value="256";const c=JSON.parse(r[0].receipt);c.functions[0].blocks[0].ops[0].integer="256";r[0].receipt=JSON.stringify(c)});
deny((p,r)=>{r[0].receipt=" ".repeat(1048577)});
deny((p,r)=>{p.backends[0].artifacts=[]});
const p=clone(plan),r=clone(row),c=clone(cfg);
p.backends.push({...clone(backend),producer:"atto-source.net",mode:"native-stdout-i64"});r.producer=c.producer="atto-source.net";r.mode="native-stdout-i64";r.receipt=JSON.stringify(c);
const multi=qualifyScalarMatrix(p,[row,r]);if(multi.cells.length!==2)throw Error("multi");
console.log(JSON.stringify({positive_matrices:2,negative_controls:failures}));
