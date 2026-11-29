import {evaluateScalarCfg} from "./scalar_cfg_execute.mjs";
const doc=blocks=>({schema:"atto-index-scalar-cfg-v1",producer:"reference",unit:"main.atto",source_sha256:"0".repeat(64),scope:"normal-flow-scalar-ssa",functions:[{name:"main",ret:"int",params:[],entry:"entry",blocks}]});
const ci=(id,integer)=>({id,op:"ConstantI64",type:"int",integer:String(integer)});
const binary=(id,op,left,right,type="int")=>({id,op,left,right,type});
const block=(id,params,ops,term)=>({id,params,ops,term});
const ret=value=>({op:"return",value}),jump=(target,args)=>({op:"jump",edge:{target,args}});
const eq=(got,want)=>{if(JSON.stringify(got)!==JSON.stringify(want))throw Error(JSON.stringify({got,want}))};
let checked=0;
const max=(1n<<63n)-1n,min=-(1n<<63n);
for(const a of [min,min+1n,-42n,-1n,0n,1n,42n,max-1n,max])
for(const b of [min,min+1n,-42n,-1n,0n,1n,42n,max-1n,max])
for(const [op,ref] of [["CheckedAdd",(a,b)=>a+b],["CheckedSubtract",(a,b)=>a-b],["CheckedMultiply",(a,b)=>a*b],["CheckedDivide",(a,b)=>a/b]]){
 let want;
 if(op==="CheckedDivide"&&b===0n)want={outcome:"trap",reason:"division_by_zero"};
 else {const v=ref(a,b);want=v<min||v>max?{outcome:"trap",reason:"overflow"}:{outcome:"returned",value:v.toString()}}
 eq(evaluateScalarCfg(doc([block("entry",[],[ci(0,a),ci(1,b),binary(2,op,0,1)],ret(2))])),want);checked++;
}
// Loop with typed block parameters and a backedge. Edge args transfer simultaneously.
const loop=doc([
 block("entry",[],[ci(0,0),ci(1,1),ci(2,3)],jump("loop",[0,1])),
 block("loop",[{id:3,type:"int"},{id:4,type:"int"}],[binary(5,"LessThanI64",3,2,"bool")],{op:"branch",condition:5,yes:{target:"body",args:[]},no:{target:"exit",args:[4]}}),
 block("body",[],[binary(6,"CheckedAdd",3,1),binary(7,"CheckedAdd",4,3)],jump("loop",[6,7])),
 block("exit",[{id:8,type:"int"}],[],ret(8))
]);
eq(evaluateScalarCfg(loop),{outcome:"returned",value:"4"});
eq(evaluateScalarCfg(loop,2),{outcome:"inconclusive",reason:"budget"});
const wrong=JSON.parse(JSON.stringify(loop));wrong.functions[0].blocks[2].ops[1].op="CheckedSubtract";
eq(evaluateScalarCfg(wrong),{outcome:"returned",value:"-2"});
console.log(JSON.stringify({arithmetic_cases:checked,loop:"4",budget:"inconclusive",structurally_valid_wrong_semantics:"-2"}));
