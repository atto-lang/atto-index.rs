import {checkCancellationCfg} from "./resource_cfg_cancellation_v2.mjs";
function suite(check){
 const alloc={op:"alloc",resource:"r",owner:"a"},drop={op:"drop",owner:"a"},borrow={op:"borrow",owner:"a",loan:"l",kind:"shared"},end={op:"end",loan:"l"},read={op:"read",owner:"a"};
 const ops=[drop,borrow,end,read],seq=[[],...ops.map(x=>[x]),...ops.flatMap(x=>ops.map(y=>[x,y]))];
 const table={A:["D","L",null,"A"],L:[null,null,"A","L"],D:[null,null,null,null]};
 const walk=os=>{let s="A";for(const o of os){if(s===null)return null;s=table[s][ops.indexOf(o)]}return s;};
 const make=(r,e,c)=>({schema:"atto-resource-cfg-reference-v2",resources:["r"],owners:["a"],loans:["l"],entry:"entry",blocks:[{id:"entry",ops:[alloc],term:{op:"await",resume:"r",exceptional:"e",cancel:"c"}},{id:"r",ops:r,term:{op:"return"}},{id:"e",ops:e,term:{op:"throw"}},{id:"c",ops:c,term:{op:"cancel"}}]});
 let cases=0,accepted=0;
 for(const r of seq)for(const e of seq)for(const c of seq){const expected=[r,e,c].every(x=>walk(x)==="D");const actual=check(make(r,e,c)).verdict==="accept";if(expected!==actual)throw Error("oracle disagreement");cases++;accepted+=+actual;}
 const good=make([drop],[drop],[drop]);if(check(good).cancel_exits!==1)throw Error("census");
 const controls=[
  g=>g.blocks[3].term={op:"return"},
  g=>g.blocks[2].term={op:"cancel"},
  g=>g.blocks[0].ops.push(borrow),
  g=>g.blocks[0].ops.push({op:"suspend"}),
  g=>g.blocks[0].term.cancel="r",
  g=>g.blocks[0].term.cancel="missing",
  g=>g.blocks[3].ops=[],
 ];
 for(const mut of controls){const g=JSON.parse(JSON.stringify(good));mut(g);let rejected=false;try{rejected=check(g).verdict==="reject"}catch{rejected=true}if(!rejected)throw Error("control survived");}
 return {cases,accepted,denied:cases-accepted,negative_controls:controls.length};
}
console.log(JSON.stringify(suite(checkCancellationCfg)));
