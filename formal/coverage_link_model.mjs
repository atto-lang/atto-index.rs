// Finite reference policy; not a proof of SQL, Rust or producer completeness.
function model(){
 const kinds=["function","region","error"], staticKinds=["function","site","binding","guard"];
 const rows=[];for(const key of [false,true])for(const unit of [false,true])for(const pos of [false,true])for(const kind of staticKinds)rows.push({key,unit,pos,kind});
 function actual(k,rs,mut=""){
  const c=rs.filter(r=>(r.key||mut==="key")&&(r.unit||mut==="unit")&&(r.pos||mut==="position")).slice(0,2);
  if(!c.length)return "unmapped";
  if(c.length>1&&mut!=="ambiguity")return "ambiguous";
  if(mut!=="kind"&&((k==="function"&&c[0].kind!=="function")||(k==="region"&&c[0].kind!=="site")))return "unmapped";
  return "matched";
 }
 function oracle(k,rs){
  const exact=rs.filter(r=>r.key&&r.unit&&r.pos);
  if(exact.length!==1)return exact.length?"ambiguous":"unmapped";
  return (k==="error"||({function:"function",region:"site"})[k]===exact[0].kind)?"matched":"unmapped";
 }
 let cases=0,mutations={key:0,unit:0,position:0,ambiguity:0,kind:0};
 for(const k of kinds)for(const a of [null,...rows])for(const b of [null,...rows])for(const c of [null,...rows]){
   const rs=[a,b,c].filter(Boolean),expected=oracle(k,rs);
   if(actual(k,rs)!==expected)throw Error("model mismatch");
   cases++;
   for(const m of Object.keys(mutations))if(actual(k,rs,m)!==expected)mutations[m]++;
 }
 for(const n of Object.values(mutations))if(!n)throw Error("mutant escaped");
 return {cases,mutations};
}
console.log(JSON.stringify(model()));
