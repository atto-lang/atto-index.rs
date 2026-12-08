import {planCheckedEarlyDrop} from "./resource_checked_early_drop.mjs";
function suite(plan){
 const mk=(mask,read)=>({schema:"atto-resource-cfg-reference-v2",resources:["r0","r1","r2"],owners:["a0","a1","a2"],loans:[],entry:"entry",blocks:[{id:"entry",ops:[0,1,2].map(i=>({op:"alloc",resource:"r"+i,owner:"a"+i})),term:{op:"await",resume:"r",exceptional:"e",cancel:"c"}},...["r","e","c"].map((id,i)=>({id,ops:[...(read&(1<<i)?[{op:"read",owner:"a0"}]:[]),...[0,1,2].map(j=>({op:"drop",owner:"a"+j}))],term:{op:["return","throw","cancel"][i]}}))]});
 let cases=0,candidates=0,moved=0;
 for(let mask=0;mask<8;mask++)for(let read=0;read<8;read++)for(const obs of [false,true])for(const effects of [false,true]){
 const g=mk(mask,read),before=JSON.stringify(g),f={boundary:"entry",releaseTimingUnobservable:obs,completeEffects:effects,resources:[0,1,2].filter(i=>mask&(1<<i)).map(i=>"r"+i)};
 const r=plan(g,"entry",f);let n=0;if(!read&&obs&&effects)while(n<3&&(mask&(1<<n)))n++;
 if((r.verdict==="candidate")!==(n>0)||JSON.stringify(g)!==before)throw Error("candidate mismatch");
 if(n){if(r.moved.length!==n||r.moved.join(",")!==[0,1,2].slice(0,n).map(i=>"r"+i).join(","))throw Error("moved mismatch");candidates++;moved+=n;}cases++;
 }
 return {cases,candidates,unchanged:cases-candidates,moved};
}
console.log(JSON.stringify(suite(planCheckedEarlyDrop)));
