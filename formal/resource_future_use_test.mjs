import {futureUse} from "./resource_future_use.mjs";
function suite(check){
 const orders=[[],["read"],["borrow","end"],["move","back"],["read","read"]];
 const op=x=>x==="read"?{op:x,owner:"a"}:x==="borrow"?{op:x,owner:"a",loan:"l",kind:"shared"}:x==="end"?{op:x,loan:"l"}:x==="move"?{op:x,from:"a",to:"b"}:{op:"move",from:"b",to:"a"};
 let cases=0,used=0;
 for(const r of orders)for(const e of orders)for(const c of orders)for(let mask=0;mask<8;mask++){
 const blocks=[{id:"entry",ops:[{op:"alloc",resource:"r",owner:"a"}],term:{op:"await",resume:"r",exceptional:"e",cancel:"c"}}];
 for(const [i,os] of [r,e,c].entries()){const id=["r","e","c"][i],exit=["return","throw","cancel"][i];const ops=os.map(op);if(mask&(1<<i)){blocks.push({id,ops:[],term:{op:"goto",target:id+"next"}});blocks.push({id:id+"next",ops:[...ops,{op:"drop",owner:"a"}],term:{op:exit}});}else blocks.push({id,ops:[...ops,{op:"drop",owner:"a"}],term:{op:exit}});}
 const g={schema:"atto-resource-cfg-reference-v2",resources:["r"],owners:["a","b"],loans:["l"],entry:"entry",blocks};
 const v=check(g),expected=[r,e,c].some(x=>x.length>0);if(v.verdict!=="accept"||v.rows.length!==1||v.rows[0].mayUseAfter!==expected)throw Error("oracle mismatch");cases++;used+=+expected;
 }
 return {cases,used,dropOnly:cases-used};
}
console.log(JSON.stringify(suite(futureUse)));
