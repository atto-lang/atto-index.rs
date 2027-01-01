// Bounded reference model, not an execution or proof of the Rust parser.
// Run from repository root: node formal/aql_policy_model.mjs
import { readFileSync } from "node:fs";
const dispatch=/\(Service::(Coverage|Index), ("(?:\w+)"(?:\s*\|\s*"\w+")*)\)\s*=>\s*\{?\s*&\[(.*?)\]/gs;
function check(source) {
  const expected = {
    Coverage: {list_coverage_maps:{after:"Cursor?",limit:"Limit?"},coverage_summary:{map_id:"Digest!"},find_uncovered_sites:{map_id:"Digest!",after:"Ordinal?",limit:"Limit?"},find_tests_covering:{map_id:"Digest!",semantic_id:"Text!",after:"Cursor?",limit:"Limit?"}},
    Index:{
      atto_index_runs:{run:"Text?",limit:"Limit?"},
      atto_index_races:{target:"Text?",limit:"Limit?"},
      atto_index_run_diff:{before:"Text?",after:"Text?",limit:"Limit?"},
      atto_index_run_function:{target:"Text!",run:"Text?"},
      atto_index_questions:{audience:"Text?"},
      atto_index_answer:{question:"Text!",target:"Text?",limit:"Limit?"},
      atto_index_match_log:{message:"Text!",limit:"Limit?"},
      atto_index_escape_explain:{owner:"Text!",allocation_id:"Digest!",boundary:"EscapeBoundary!"},
      atto_index_fault_localization:{map_id:"Digest!",limit:"Limit?"},
      atto_index_site_test_evidence:{map_id:"Digest!",semantic_id:"Text!",after:"Cursor?",limit:"Limit?"},
      atto_index_investigate_failure_auto:{map_id:"Digest!",run_id:"Text!",max_seeds:"SeedLimit?",depth:"Depth?",limit:"SliceLimit?",max_bytes:"ByteLimit?"},
      atto_index_differential_slice:{map_id:"Digest!",left_run:"Text!",right_run:"Text!",semantic_id:"Text!",depth:"Depth?",limit:"SliceLimit?"},
      atto_index_coverage_slice:{map_id:"Digest!",run_id:"Text!",semantic_id:"Text!",depth:"Depth?",limit:"SliceLimit?"},
      atto_index_investigate_failure:{map_id:"Digest!",run_id:"Text!",semantic_id:"Text!",depth:"Depth?",limit:"SliceLimit?"},
      atto_index_contract_evidence:{map_id:"Digest!",semantic_id:"Text!",test_id:"Text!",contract_id:"Text!"},
      atto_index_compare_runs:{map_id:"Digest!",left_run:"Text!",right_run:"Text!",after:"Ordinal?",limit:"Limit?"},
      atto_index_resolve:{target:"Text!",limit:"Limit?"},atto_index_references:{target:"Text!",limit:"Limit?"},atto_index_callers:{target:"Text!",depth:"Depth?",limit:"Limit?"},atto_index_callees:{target:"Text!",depth:"Depth?",limit:"Limit?"},atto_index_paths:{to:"Text!",from:"Text?",max_paths:"Limit?",max_depth:"Depth?"},atto_index_related:{target:"Text!",direction:"Text?",max_depth:"Depth?",limit:"Limit?"},atto_index_slice:{at:"Text!",direction:"Text?",max_depth:"Depth?",limit:"Limit?"},atto_index_observed_slice:{at:"Text!",direction:"Text?",max_depth:"Depth?",limit:"Limit?"},atto_index_effects:{target:"Text!",depth:"Depth?"},atto_index_explain_non_execution:{at:"Text!"},atto_index_coverage_maps:{after:"Cursor?",limit:"Limit?"},atto_index_coverage_gaps:{map_id:"Digest!",after:"Ordinal?",limit:"Limit?"},atto_index_coverage_links:{map_id:"Digest!",after:"Ordinal?",limit:"Limit?"}}
  };
  const extracted={Coverage:{},Index:{}};
  for(const m of source.matchAll(dispatch)){
    const fields=Object.create(null);
    // Consume the entire field list and reject duplicate declarations.
    const tuple=/\("([A-Za-z_][A-Za-z0-9_]*)", (Text|Cursor|Digest|Limit|Depth|Ordinal|SeedLimit|ByteLimit|SliceLimit|EscapeBoundary), (true|false)\)/y;
    const list=m[3].replace(/\s+/g," ").trim().replace(/,\s*$/,"");
    let pos=0;
    while(pos<list.length){
      tuple.lastIndex=pos;
      const x=tuple.exec(list);
      if(!x)throw Error("unparsed source field at offset "+pos);
      if(Object.hasOwn(fields,x[1]))throw Error("duplicate source field: "+x[1]);
      fields[x[1]]=x[2]+(x[3]==="true"?"!":"?");
      pos=tuple.lastIndex;
      if(pos===list.length)break;
      if(list.slice(pos,pos+2)!==", ")throw Error("unparsed source field separator");
      pos+=2;
      if(pos===list.length)throw Error("trailing source field separator");
    }
    for(const name of [...m[2].matchAll(/"(\w+)"/g)].map(x=>x[1])){
      if(Object.hasOwn(extracted[m[1]],name))throw Error("duplicate source dispatch entry: "+name);
      extracted[m[1]][name]=fields;
    }
  }
  const canon=x=>JSON.stringify(Object.fromEntries(Object.entries(x).sort(([a],[b])=>a<b?-1:a>b?1:0).map(([k,v])=>[k,typeof v==="object"?JSON.parse(canon(v)):v])));
  if(canon(extracted)!==canon(expected))throw Error("source dispatch table differs from independent contract");
  const boundaries=["return","longer_lived_store","suspension","actor_task","foreign","unknown","deferred"];
  const good={EscapeBoundary:"return",SeedLimit:2,ByteLimit:4096,SliceLimit:50,Text:"x",Cursor:"",Digest:"a".repeat(64),Limit:50,Depth:3,Ordinal:-1};
  const samples=[...boundaries,"RETURN",5,6,50,51,4095,4096,262144,262145,null,false,true,0,1,8,9,100,101,-1,-2,1.5,1000000,1000001,"","f","a".repeat(64),"A".repeat(64),"\u0000","x".repeat(512),"x".repeat(513),"é".repeat(256),"é".repeat(257),"😀".repeat(128),"😀".repeat(129),[],{}];
  const valid=(kind,v)=>{if(kind==="EscapeBoundary")return boundaries.includes(v);if(kind==="Text"||kind==="Cursor")return typeof v==="string"&&Buffer.byteLength(v,"utf8")<=512&&!/[\u0000-\u001f\u007f-\u009f]/.test(v)&&(kind==="Cursor"||v.length>0);if(kind==="Digest")return typeof v==="string"&&/^[0-9a-f]{64}$/.test(v);const [lo,hi]={SeedLimit:[1,5],ByteLimit:[4096,262144],SliceLimit:[1,50],Limit:[1,100],Depth:[1,8],Ordinal:[-1,1000000]}[kind];return Number.isSafeInteger(v)&&v>=lo&&v<=hi;};
  function accept(service,name,pairs,mut=""){
    const f=extracted[service][name];if(!f)return mut==="unknown";
    const seen=new Set();
    for(const [key,val] of pairs){if(!Object.hasOwn(f,key)||(seen.has(key)&&mut!=="duplicate")||(!valid(f[key].slice(0,-1),val)&&mut!=="range"))return false;seen.add(key);}
    return Object.entries(f).every(([k,v])=>!v.endsWith("!")||seen.has(k)||mut==="required");
  }
  const tests=[];
  for(const [service,tools] of Object.entries(expected)){
    for(const [name,spec] of Object.entries(tools)){
      const fields=Object.keys(spec),required=fields.filter(k=>spec[k].endsWith("!"));
      const all=fields.map(k=>[k,good[spec[k].slice(0,-1)]]);
      for(let mask=0;mask<(1<<fields.length);mask++){const rows=all.filter((_,i)=>mask&(1<<i));tests.push([service,name,rows,required.every(k=>rows.some(r=>r[0]===k))]);}
      for(const key of fields){for(const val of samples){tests.push([service,name,all.map(([k,v])=>[k,k===key?val:v]),valid(spec[key].slice(0,-1),val)]);}tests.push([service,name,[...all,[key,good[spec[key].slice(0,-1)]]],false]);}
      tests.push([service,name,[...all,["unexpected",1]],false]);
      tests.push([service==="Index"?"Coverage":"Index",name,all,false]);
    }
    for(const name of ["execute_sql","execute_aql","atto_index_query","import_run","update","unknown"])tests.push([service,name,[],false]);
  }
  for(const [s,n,a,want] of tests)if(accept(s,n,a)!==want)throw Error("model disagrees with contract");
  const mutants={};
  for(const m of ["unknown","duplicate","range","required"]){mutants[m]=tests.filter(([s,n,a,want])=>accept(s,n,a,m)!==want).length;if(!mutants[m])throw Error("undetected mutant "+m);}
  return {cases:tests.length,mutants,tools:Object.values(extracted).reduce((n,x)=>n+Object.keys(x).length,0)};
}
const source=readFileSync("src/aql.rs","utf8");
const baseline=check(source);
let schemaMutations=0;
for(const row of source.matchAll(dispatch)){
  for(const field of row[3].matchAll(/\("([A-Za-z_][A-Za-z0-9_]*)", (\w+), (true|false)\)/g)){
    for(const mutation of [
      row[0].replace(field[0],field[0]+", "+field[0]),
      row[0].replace(field[0],field[0]+", /* unexpected field-list text */"),
      row[0].replace(field[0],field[0].replace(field[2],"UnknownKind"))
    ]){
      let denied=false;
      try{check(source.replace(row[0],mutation));}catch{denied=true;}
      if(!denied)throw Error("undetected dispatch schema mutation: "+field[1]);
      schemaMutations++;
    }
  }
}
if(schemaMutations===0)throw Error("no dispatch schema mutations executed");
console.log(JSON.stringify({...baseline,schemaMutations}));
