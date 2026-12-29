import {checkCancellationCfg} from "./resource_cfg_cancellation_v2.mjs";
function suite(check){
 const op=(i,j)=>({op:"alloc",resource:"r"+i,owner:"a"+j}),drop=j=>({op:"drop",owner:"a"+j});
 let cases=0,retained=0;
 for(let mask=0;mask<256;mask++){
  const resources=Array.from({length:8},(_,i)=>"r"+i),owners=Array.from({length:8},(_,i)=>"a"+i);
  const pre=[],post=[],expected=[];
  for(let i=0;i<8;i++){pre.push(op(i,i));if(mask&(1<<i)){post.push(drop(i));expected.push({resource:"r"+i,owner:"a"+i});}else pre.push(drop(i));}
  const g={schema:"atto-resource-cfg-reference-v2",resources,owners,loans:[],entry:"entry",blocks:[{id:"entry",ops:pre,term:{op:"await",resume:"r",exceptional:"e",cancel:"c"}},...["r","e","c"].map((id,i)=>({id,ops:post,term:{op:["return","throw","cancel"][i]}}))]};
  const r=check(g);
  if(r.verdict!=="accept"||JSON.stringify(r.suspensions)!==JSON.stringify([{block:"entry",operation:pre.length,retained:expected}]))throw Error("census mismatch "+mask);
  cases++;retained+=expected.length;
  if(post.length){g.blocks[3].ops=post.slice(1);if(check(g).verdict!=="reject")throw Error("missing cleanup accepted");}
 }
 return {cases,retained,missing_cleanup_rejected:255};
}
console.log(JSON.stringify(suite(checkCancellationCfg)));
