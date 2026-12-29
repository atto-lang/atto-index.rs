import {checkCancellationCfg} from "./resource_cfg_cancellation_v2.mjs";
import {planEarlyDrop} from "./resource_early_drop_candidate.mjs";
function suite(check,plan){
 const orders=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
 const make=(x,y,z)=>({schema:"atto-resource-cfg-reference-v2",resources:["r0","r1","r2"],owners:["a0","a1","a2"],loans:[],entry:"entry",blocks:[{id:"entry",ops:[0,1,2].map(i=>({op:"alloc",owner:"a"+i,resource:"r"+i})),term:{op:"await",resume:"r",exceptional:"e",cancel:"c"}},...[x,y,z].map((order,i)=>({id:["r","e","c"][i],ops:order.map(n=>({op:"drop",owner:"a"+n})),term:{op:["return","throw","cancel"][i]}}))]});
 const facts=mask=>({boundary:"entry",releaseTimingUnobservable:true,completeEffects:true,resources:[0,1,2].filter(i=>mask&(1<<i)).map(i=>"r"+i)});
 let cases=0,candidates=0,moved=0;
 for(const x of orders)for(const y of orders)for(const z of orders)for(let mask=0;mask<8;mask++){
  const g=make(x,y,z),before=JSON.stringify(g),r=plan(g,"entry",facts(mask));
  let n=0;while(n<3&&x[n]===y[n]&&x[n]===z[n]&&(mask&(1<<x[n])))n++;
  if(JSON.stringify(g)!==before||(n>0)!==(r.verdict==="candidate"))throw Error("candidate disagreement");
  if(n){if(r.moved.join(",")!==x.slice(0,n).map(i=>"r"+i).join(",")||check(r.graph).verdict!=="accept")throw Error("rewrite disagreement");candidates++;moved+=n;}
  cases++;
 }
 const g=make(orders[0],orders[0],orders[0]);
 const controls=[null,{...facts(7),completeEffects:false},{...facts(7),releaseTimingUnobservable:false},{...facts(7),resources:["r0","r0"]},{...facts(7),boundary:"other"}];
 for(const f of controls)if(plan(g,"entry",f).verdict!=="unchanged")throw Error("missing evidence accepted");
 const read=JSON.parse(JSON.stringify(g));read.blocks[2].ops.unshift({op:"read",owner:"a0"});
 if(plan(read,"entry",facts(7)).verdict!=="unchanged")throw Error("read crossed");
 // Shared successor with same valid entry state: one other predecessor.
 const shared=JSON.parse(JSON.stringify(g));
 shared.entry="start";shared.blocks[0].ops=[];
 shared.blocks.push({id:"start",ops:g.blocks[0].ops,term:{op:"branch",yes:"entry",no:"alternate"}},{id:"alternate",ops:[],term:{op:"goto",target:"r"}});
 if(check(shared).verdict!=="accept"||plan(shared,"entry",facts(7)).reason!=="shared_successor")throw Error("shared successor");
 return {cases,candidates,unchanged:cases-candidates,moved,negative_controls:7};
}
console.log(JSON.stringify(suite(checkCancellationCfg,planEarlyDrop)));
