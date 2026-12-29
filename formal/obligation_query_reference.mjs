// Abstract pinned query and pagination model; not the Rust/SQLite implementation.
import assert from 'node:assert/strict';
const pins=['generation','graph','path','obligation'];
let checks=0,admitted=0,denied=0,pages=0,omissions=0;
function model(req,stored){
 if(!stored.parent||pins.slice(0,3).some(k=>req[k]!==stored[k]))return 'ERROR';
 if(!stored.present)return req.op==='snapshot'?'MISSING':'ERROR';
 if(req.op==='snapshot')return 'PARTIAL';
 return req.obligation===stored.obligation?'PARTIAL':'ERROR';
}
for(let mask=0;mask<16;mask++)for(let parent of [false,true])for(let present of [false,true])for(let op of ['snapshot','findings']){
 const stored={parent,present,generation:1,graph:1,path:1,obligation:1};
 const req={op,...Object.fromEntries(pins.map((k,i)=>[k,(mask>>i)&1]))};
 const result=model(req,stored);
 const expected=!parent||((mask&7)!==7)?'ERROR':!present?(op==='snapshot'?'MISSING':'ERROR'):(op==='snapshot'||mask===15?'PARTIAL':'ERROR');
 assert.equal(result,expected);checks++;if(result==='PARTIAL')admitted++;else denied++;
}
for(let total=0;total<=85;total++)for(let limit=1;limit<=100;limit++)for(let budget of [1,2,64,128]){
 const all=Array.from({length:total},(_,i)=>({id:i,length:(i*17)%150+1}));
 let reconstructed=[];
 for(let offset=0;;){
  const items=all.slice(offset,offset+limit).map(w=>({...w,nodes:w.length<=budget?Array.from({length:w.length},(_,i)=>i):null}));
  const next=offset+items.length<total?offset+items.length:null;
  for(const w of items){assert.equal(w.nodes===null,w.length>budget);if(w.nodes===null)omissions++;else assert.equal(w.nodes.length,w.length)}
  reconstructed.push(...items.map(w=>w.id));pages++;
  if(next===null)break;
  assert.ok(next>offset);offset=next;
 }
 assert.deepEqual(reconstructed,all.map(w=>w.id));
}
console.log(JSON.stringify({pinChecks:checks,admitted,denied,pages,omissions}));
