import {verifyScalarGuestCohort} from "./scalar_guest_evidence_cohort.mjs";
const sha="a".repeat(64);
const make=(n,mode="signed-i64")=>{
 const value=String(n),expected={source_sha256:sha,value,producers:[{producer:"reference-a",unit:"src/a.atto",mode},{producer:"reference-b",unit:"src/b.atto",mode:"signed-i64"}]};
 const observations=expected.producers.map((p,i)=>({receipt:{schema:"atto-index-scalar-cfg-v1",producer:p.producer,unit:p.unit,source_sha256:sha,scope:"normal-flow-scalar-ssa",functions:[{name:"main",params:[],ret:"int",entry:"entry",blocks:[{id:"entry",params:[],ops:[{id:0,type:"int",op:"ConstantI64",integer:value}],term:{op:"return",value:0}}]}]},source_sha256:sha,guest_sha256:String(i+1).repeat(64),mode:p.mode,value}));
 return {expected,observations};
};
let checks=0;
for(let n=0;n<256;n++){const {expected,observations}=make(n,"exit-u8");if(verifyScalarGuestCohort(expected,observations.reverse()).value!==String(n))throw Error("result");checks++;}
for(const n of [-(1n<<63n),-1n,256n,(1n<<63n)-1n]){const {expected,observations}=make(n);verifyScalarGuestCohort(expected,observations);checks++;}
const mutations=[
 x=>x.observations.pop(),x=>x.observations[1]=x.observations[0],
 x=>x.observations[0].receipt.producer="other",x=>x.observations[0].receipt.unit="other",
 x=>x.observations[0].receipt.source_sha256="b".repeat(64),
 x=>x.observations[0].source_sha256="b".repeat(64),x=>x.observations[0].guest_sha256="bad",
 x=>x.observations[0].mode="exit-u8",x=>x.observations[0].value="7",
 x=>x.observations[0].receipt.functions[0].blocks[0].ops[0].integer="7",
 x=>x.observations[0].receipt.functions[0].blocks[0].term.value=8,
 x=>x.expected.producers[1].producer=x.expected.producers[0].producer,
 x=>x.expected.value="042",x=>x.expected.value="-0",x=>x.observations[0].extra=true
];
for(const mutate of mutations){const x=make(42);mutate(x);let fail=false;try{verifyScalarGuestCohort(x.expected,x.observations)}catch{fail=true}if(!fail)throw Error("mutant admitted");}
for(const n of [-1,256,257]){const x=make(n,"exit-u8");let fail=false;try{verifyScalarGuestCohort(x.expected,x.observations)}catch{fail=true}if(!fail)throw Error("truncated exit status admitted");}
console.log(JSON.stringify({positive_controls:checks,negative_controls:mutations.length+3}));
