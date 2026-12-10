import {checkResourceCfgWithSuspension} from "./resource_cfg_checker.mjs";
// Strict host reference; not a complete compiler IR or liveness certificate.
export function checkCancellationCfg(g) {
 const need=(b,m)=>{if(!b)throw Error(m)};
 const exact=(x,ks)=>x&&typeof x==="object"&&!Array.isArray(x)&&Object.keys(x).length===ks.length&&ks.every(k=>Object.hasOwn(x,k));
 need(exact(g,["schema","resources","owners","loans","entry","blocks"])&&g.schema==="atto-resource-cfg-reference-v2","schema");
 need(Array.isArray(g.blocks)&&g.blocks.length>0&&g.blocks.length<=64,"block budget");
 const map=new Map();
 for(const b of g.blocks){need(exact(b,["id","ops","term"])&&typeof b.id==="string"&&!b.id.startsWith("_atto_cancel_edge_")&&!map.has(b.id)&&Array.isArray(b.ops),"block");map.set(b.id,b);}
 need(map.has(g.entry),"entry");
 const blocks=[],edges=new Map();let awaits=0;
 for(const b of g.blocks){
  const t=b.term;need(t&&typeof t.op==="string","terminator");
  need(b.ops.every(o=>o&&o.op!=="suspend"),"explicit await terminator required");
  let lowered=t,ops=b.ops.slice(),es=[];
  if(t.op==="await"){
   need(exact(t,["op","resume","exceptional","cancel"])&&new Set([t.resume,t.exceptional,t.cancel]).size===3,"await successors");
   const intermediate="_atto_cancel_edge_"+awaits++;
   ops.push({op:"suspend"});
   lowered={op:"branch",yes:t.resume,no:intermediate};
   blocks.push({id:intermediate,ops:[],term:{op:"branch",yes:t.exceptional,no:t.cancel}});
   es=[[t.resume,false],[t.exceptional,false],[t.cancel,true]];
  }else if(["return","throw","raise","cancel"].includes(t.op)){
   need(exact(t,["op"]),"exit shape");lowered={op:t.op==="return"?"return":"throw"};
  }else if(t.op==="goto"){es=[[t.target,false]];}
  else if(t.op==="branch"){es=[[t.yes,false],[t.no,false]];}
  else if(t.op==="may_fail"){es=[[t.normal,false],[t.exceptional,false]];}
  else throw Error("unsupported terminator");
  need(es.every(([x])=>map.has(x)),"dangling edge");
  edges.set(b.id,es);blocks.push({id:b.id,ops,term:lowered});
 }
 const result=checkResourceCfgWithSuspension({...g,schema:"atto-resource-cfg-reference-v1",blocks});
 if(result.verdict!=="accept")return result;
 const pending=[[g.entry,false]],seen=new Set(),exits={return:0,throw:0,raise:0,cancel:0},exitKeys=new Set();
 for(let at=0;at<pending.length;at++){
  const [id,cancelled]=pending[at],key=JSON.stringify([id,cancelled]);if(seen.has(key))continue;seen.add(key);
  const t=map.get(id).term,es=edges.get(id);
  if(cancelled&&t.op==="await")return {verdict:"reject",reason:"await_during_cancellation",block:id};
  if(!es.length){
   if(cancelled!==(t.op==="cancel"))return {verdict:"reject",reason:"wrong_cancellation_exit",block:id};
   if(!exitKeys.has(id)){exitKeys.add(id);exits[t.op]++;}
  }
  for(const [target,c] of es)pending.push([target,cancelled||c]);
 }
 return {verdict:"accept",scope:"explicit_single_generation_resource_events_with_cancel",blocks:map.size,awaits,normal_exits:exits.return,throw_exits:exits.throw,raise_exits:exits.raise,cancel_exits:exits.cancel,suspensions:result.suspensions};
}
