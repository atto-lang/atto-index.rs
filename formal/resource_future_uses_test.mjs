import {resourceFutureUses} from "./resource_future_uses.mjs";
function suite(analyze){
 const names=["r0","r1","r2"],owners=["a0","a1","a2"];
 const mk=(masks,cycle=false)=>({schema:"atto-resource-cfg-reference-v2",resources:names,owners,loans:[],entry:"entry",blocks:[{id:"entry",ops:names.map((r,i)=>({op:"alloc",resource:r,owner:owners[i]})),term:{op:"await",resume:"r",exceptional:"e",cancel:"c"}},...["r","e","c"].flatMap((id,i)=>[
 {id,ops:owners.filter((_,j)=>masks[i]&(1<<j)).map(owner=>({op:"read",owner})),term:cycle&&i===0?{op:"branch",yes:"r",no:"finish_r"}:{op:"goto",target:"finish_"+id}},
 {id:"finish_"+id,ops:owners.map(owner=>({op:"drop",owner})),term:{op:["return","throw","cancel"][i]}}
 ])]});
 let cases=0,entries=0,cleanupOnly=0;
 for(let x=0;x<8;x++)for(let y=0;y<8;y++)for(let z=0;z<8;z++)for(const cycle of [false,true]){
  const masks=[x,y,z],r=analyze(mk(masks,cycle));
  if(r.verdict!=="accept"||r.suspensions.length!==1)throw Error("unexpected graph");
  r.suspensions[0].retained.forEach((v,i)=>{
   const expected=Object.fromEntries(["resume","exceptional","cancel"].map((k,j)=>[k,{use:!!(masks[j]&(1<<i)),drop:true}]));
   if(v.resource!==names[i]||JSON.stringify(v.paths)!==JSON.stringify(expected)||v.cleanupOnly!==!( (x|y|z)&(1<<i)))throw Error("oracle mismatch");
   entries++;cleanupOnly+=+v.cleanupOnly;
  });cases++;
 }
 const moved=mk([0,0,0]);moved.owners=[...owners,"tmp"];moved.blocks.find(b=>b.id==="r").ops=[{op:"move",from:"a0",to:"tmp"},{op:"move",from:"tmp",to:"a0"}];
 if(!analyze(moved).suspensions[0].retained[0].paths.resume.use)throw Error("move missed");
 const bad=mk([0,0,0]);bad.blocks.find(b=>b.id==="finish_c").ops.pop();if(analyze(bad).verdict!=="reject")throw Error("bad cleanup");
 return {cases,entries,cleanupOnly,move_control:1,invalid_cleanup_control:1};
}
console.log(JSON.stringify(suite(resourceFutureUses)));
