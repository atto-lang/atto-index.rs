import {verifyScalarCfg} from "./scalar_cfg_checker.mjs";
const fixture=()=>({schema:"atto-index-scalar-cfg-v1",producer:"reference",unit:"src/main.atto",source_sha256:"0".repeat(64),scope:"normal-flow-scalar-ssa",functions:[
 {name:"choose",ret:"int",entry:"entry",params:["bool","int","int"],blocks:[
  {id:"entry",params:[],ops:[{id:0,type:"bool",op:"Argument",integer:"0"},{id:1,type:"int",op:"Argument",integer:"1"},{id:2,type:"int",op:"Argument",integer:"2"}],term:{op:"branch",condition:0,yes:{target:"left",args:[]},no:{target:"right",args:[]}}},
  {id:"left",params:[],ops:[{id:3,type:"int",op:"CheckedAdd",left:1,right:2}],term:{op:"jump",edge:{target:"join",args:[3]}}},
  {id:"right",params:[],ops:[],term:{op:"jump",edge:{target:"join",args:[2]}}},
  {id:"join",params:[{id:4,type:"int"}],ops:[],term:{op:"return",value:4}}]},
 {name:"main",ret:"int",entry:"entry",params:[],blocks:[{id:"entry",params:[],ops:[{id:0,type:"bool",op:"ConstantBool",boolean:true},{id:1,type:"int",op:"ConstantI64",integer:"21"},{id:2,type:"int",op:"Call",target:"choose",args:[0,1,1]}],term:{op:"return",value:2}}]}
]});
const check=(ok,msg)=>{if(!ok)throw Error(msg)};
const good=verifyScalarCfg(fixture());
check(good.functions===2&&good.blocks===5&&good.definitions===8&&good.edges===4,"positive inventory");
const mutations=[
 ["non-dominating branch value",d=>d.functions[0].blocks[2].term.edge.args=[3]],
 ["same-block forward use",d=>d.functions[0].blocks[1].ops[0].left=3],
 ["undefined value",d=>d.functions[0].blocks[3].term.value=9],
 ["wrong edge arity",d=>d.functions[0].blocks[1].term.edge.args=[]],
 ["wrong edge type",d=>d.functions[0].blocks[1].term.edge.args=[0]],
 ["bad call argument type",d=>d.functions[1].blocks[0].ops[2].args=[1,1,1]],
 ["unknown call",d=>d.functions[1].blocks[0].ops[2].target="missing"],
 ["bad return type",d=>d.functions[1].blocks[0].term.value=0],
 ["invalid target",d=>d.functions[0].blocks[0].term.yes.target="missing"],
 ["unreachable block",d=>d.functions[0].blocks[0].term.no.target="left"],
 ["duplicate SSA",d=>d.functions[0].blocks[3].params[0].id=3],
 ["out-of-range integer",d=>d.functions[1].blocks[0].ops[1].integer="9223372036854775808"],
 ["forged extra opcode field",d=>d.functions[1].blocks[0].ops[1].left=0],
 ["unsupported opcode",d=>d.functions[1].blocks[0].ops[1].op="Unknown"],
 ["unpaired Unicode surrogate",d=>d.unit="x\ud800"],
 ["wrong scope",d=>d.scope="full-ownership"]
];
for(const [label,mutate] of mutations){const d=fixture();mutate(d);let rejected=false;try{verifyScalarCfg(d)}catch{rejected=true}check(rejected,label)}
// Exhaustively compare deletion-reachability dominance to a separately
// computed predecessor fixed point for every reachable directed 3-node graph.
let graphs=0,pairs=0;
for(let mask=0;mask<512;mask++){
 const adj=Array.from({length:3},(_,i)=>[0,1,2].filter(j=>mask&(1<<(3*i+j))));
 const reach=omit=>{const set=new Set(),q=omit===0?[]:[0];for(let i=0;i<q.length;i++){const v=q[i];if(set.has(v))continue;set.add(v);for(const w of adj[v])if(w!==omit)q.push(w)}return set};
 if(reach(-1).size!==3)continue;graphs++;
 const pred=[0,1,2].map(v=>[0,1,2].filter(u=>adj[u].includes(v)));
 const dom=[1,7,7];let changed;
 do{changed=false;for(let v=1;v<3;v++){const next=pred[v].reduce((a,p)=>a&dom[p],7)|(1<<v);if(next!==dom[v]){dom[v]=next;changed=true}}}while(changed);
 for(let d=0;d<3;d++)for(let b=0;b<3;b++){check(!reach(d).has(b)===Boolean(dom[b]&(1<<d)),"dominance equivalence");pairs++}
}
console.log(JSON.stringify({positive:good,mutations:mutations.length,graphs,dominance_pairs:pairs}));
