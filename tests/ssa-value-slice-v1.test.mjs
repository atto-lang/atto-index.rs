import {traceSsaValue,traceScalarCfgValue} from '../tools/ssa-value-slice-v1.mjs';
import {deriveScalarDivisionCandidates} from '../tools/scalar-cfg-ssa-bridge.mjs';
const unit='src/slice.atto',digest='a'.repeat(64);
const c=(id,value)=>({id,type:'int',op:'const',value:String(value)});
const op=(id,...args)=>({id,type:'int',op:'add',args});
const phi=(id,inputs)=>({id,type:'int',inputs});
const b=(term,ops=[],phis=[])=>({phis,ops,term});
const j=to=>({op:'jump',to}),ret=value=>({op:'return',value});
const cond=(yes,no)=>({op:'branch',cond:'p',yes,no});
const fn=(id,params,result,blocks)=>({id,params,result,blocks});
const d=functions=>({schema:'atto-ssa-evidence-v1',unit,source_sha256:digest,compiler:'atto-source.net',compiler_version:'test-v1',functions});
const need=(ok,msg)=>{if(!ok)throw Error(msg)};
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
const trace=(doc,v,owner='main/1')=>traceSsaValue(JSON.stringify(doc),unit,digest,owner,v);
let cases=0,edges=0,negatives=0;
function check(result,expectedIds,expectedEdges,expectedOrigins){
  need(same(result.nodes.map(n=>n.id),[...expectedIds].sort()),'node inventory');
  const actual=result.edges.map(e=>[e.dst,e.src,e.kind,e.index??e.predecessor]);
  const multiset=xs=>xs.map(x=>JSON.stringify(x)).sort();
  need(same(multiset(actual),multiset(expectedEdges)),'edge multiplicity or slot');
  need(same(result.origins.map(x=>x.id),[...expectedOrigins].sort()),'origin inventory');
  for(const k of ['control_dependencies_included','interprocedural_dependencies_complete','source_binding_mapping_verified','path_feasibility_verified','producer_attested','semantic_equivalence_proved','merge_eligible','g8_certified'])need(result[k]===false,'overclaim '+k);
  need(result.structural_valid===true,'missing verification');
  cases++;edges+=actual.length;
}
const params=[{id:'p',type:'bool'}];
for(const l of ['a','b'])for(const r of ['a','b'])for(const x of ['m','n'])for(const y of ['m','n'])
for(const reversed of [false,true]){
  const mk=(a,z)=>{const i=[{from:1,id:a},{from:2,id:z}];return reversed?i.reverse():i;};
  const doc=d([fn('main/1',params,'int',[
    b(cond(1,2),[c('a',1),c('b',2),c('dead',99)]),b(j(3)),b(j(3)),
    b(ret('out'),[op('out',x,y)],[phi('m',mk(l,r)),phi('n',mk(r,l))])
  ])]);
  const es=[['out',x,'operand',0],['out',y,'operand',1]],ids=new Set(['out',x,y]),origins=new Set();
  for(const z of new Set([x,y])){
    const [a0,a1]=z==='m'?[l,r]:[r,l];
    es.push([z,a0,'phi_input',1],[z,a1,'phi_input',2]);ids.add(a0);ids.add(a1);origins.add(a0);origins.add(a1);
  }
  check(trace(doc,'out'),ids,es,origins);
}
const loop=d([fn('main/1',params,'int',[
  b(j(1),[c('start',0)]),b(cond(2,3),[],[phi('x',[{from:0,id:'start'},{from:2,id:'next'}])]),
  b(j(1),[c('one',1),op('next','x','one')]),b(ret('x'))
])]);
check(trace(loop,'x'),['x','start','next','one'],[['x','start','phi_input',0],['x','next','phi_input',2],['next','x','operand',0],['next','one','operand',1]],['start','one']);
const call=d([fn('helper/1',[{id:'v',type:'int'}],'int',[b(ret('v'))]),
  fn('main/1',params,'int',[b(ret('out'),[c('arg',7),{id:'result',type:'int',op:'call',callee:'helper/1',args:['arg']},op('out','result','result')])])]);
const result=trace(call,'out');
check(result,['out','result'],[['out','result','operand',0],['out','result','operand',1]],['result']);
need(same(result.nodes.find(n=>n.id==='result').args,['arg']),'opaque evaluation args lost');
const cfg={schema:'atto-index-scalar-cfg-v1',producer:'atto-source.net',unit,source_sha256:digest,scope:'normal-flow-scalar-ssa',functions:[{name:'select',params:['int','bool'],ret:'int',entry:'entry',blocks:[
 {id:'entry',params:[],ops:[{id:0,type:'int',op:'Argument',integer:'0'},{id:1,type:'bool',op:'Argument',integer:'1'},{id:2,type:'int',op:'ConstantI64',integer:'2'}],term:{op:'branch',condition:1,yes:{target:'join',args:[0]},no:{target:'other',args:[]}}},
 {id:'other',params:[],ops:[],term:{op:'jump',edge:{target:'join',args:[2]}}},
 {id:'join',params:[{id:3,type:'int'}],ops:[],term:{op:'return',value:3}}
]}, {name:'main',params:[],ret:'int',entry:'entry',blocks:[{id:'entry',params:[],ops:[{id:0,type:'int',op:'ConstantI64',integer:'0'}],term:{op:'return',value:0}}]}]};
check(traceScalarCfgValue(cfg,unit,digest,'select',3),['p0','v2','v3'],[['v3','p0','phi_input',0],['v3','v2','phi_input',1]],['p0','v2']);
check(traceScalarCfgValue(cfg,unit,digest,'select',0),['p0'],[],['p0']);
function deny(thunk){let failed=false;try{thunk();}catch{failed=true;}need(failed,'invalid evidence admitted');negatives++;}
deny(()=>trace(loop,'missing'));
deny(()=>trace(loop,'x','absent/1'));
deny(()=>traceSsaValue(JSON.stringify(loop),unit,'b'.repeat(64),'main/1','x'));
const invalid=JSON.parse(JSON.stringify(loop));invalid.functions[0].blocks[1].phis[0].inputs[0].id='next';
deny(()=>trace(invalid,'x'));
deny(()=>traceSsaValue(JSON.stringify(loop).replace('"schema":','"schema":"bad","schema":'),unit,digest,'main/1','x'));
deny(()=>traceScalarCfgValue(cfg,unit,digest,'select',99));
deny(()=>traceScalarCfgValue(cfg,unit,digest,'select',-1));
for(const id of [-0,65536,1.5,NaN,Infinity,'0',null])
  deny(()=>traceScalarCfgValue(cfg,unit,digest,'select',id));
deny(()=>traceScalarCfgValue(cfg,unit,'b'.repeat(64),'select',3));
const wrong=JSON.parse(JSON.stringify(cfg));wrong.functions[0].blocks[0].term.yes.args=[1];
deny(()=>traceScalarCfgValue(wrong,unit,digest,'select',3));
console.log(JSON.stringify({cases,edges,negatives}));


// Full permitted definition inventory: iterative traversal must preserve
// both operand slots even when every operation uses the same value twice.
const chainOps=[c('v0',1)];
for(let i=1;i<4096;i++)chainOps.push(op('v'+i,'v'+(i-1),'v'+(i-1)));
const chain=d([fn('main/0',[],'int',[b(ret('v4095'),chainOps)])]);
const chainSlice=trace(chain,'v4095','main/0');
need(chainSlice.nodes.length===4096&&chainSlice.edges.length===8190,'full-budget chain inventory');
need(same(chainSlice.origins.map(o=>o.id),['v0']),'full-budget chain origin');
const byDestination=new Map();
for(const e of chainSlice.edges){
  if(!byDestination.has(e.dst))byDestination.set(e.dst,[]);
  byDestination.get(e.dst).push(e);
}
for(let i=1;i<4096;i++){
  const pair=byDestination.get('v'+i);
  need(pair?.length===2&&pair.every((e,j)=>e.src==='v'+(i-1)&&e.kind==='operand'&&e.index===j),'chain operand identity');
}
const over=JSON.parse(JSON.stringify(chain));
over.functions[0].blocks[0].ops.push(op('v4096','v4095','v4095'));
over.functions[0].blocks[0].term=ret('v4096');
deny(()=>trace(over,'v4096','main/0'));
// Function-local IDs may be reused across different functions without
// leaking nodes or origins from another function.
const isolated=d([fn('helper/0',[],'int',[b(ret('shared'),[c('shared',99)])]),
  fn('main/0',[],'int',[b(ret('shared'),[c('shared',7)])])]);
for(const [owner,expected] of [['helper/0','99'],['main/0','7']]){
  const one=trace(isolated,'shared',owner);
  need(one.nodes.length===1&&one.nodes[0].value===expected&&one.origins.length===1&&one.edges.length===0,'function-local slice identity');
}
console.log(JSON.stringify({fullBudgetDefinitions:4096,fullBudgetEdges:8190,additionalNegatives:1,isolatedFunctions:2}));

// Joint regression: division-candidate and slicing APIs agree on operation
// identity and ordered operands, without certifying or eliding checks.
const boundaries=[-(1n<<63n),-1n,0n,1n,(1n<<63n)-1n];
let jointCases=0,jointSafe=0;
for(const lhs of boundaries)for(const rhs of boundaries){
  const doc=JSON.parse(JSON.stringify(cfg));
  doc.functions=[{name:'main',params:[],ret:'int',entry:'entry',blocks:[
    {id:'entry',params:[],ops:[
      {id:0,type:'int',op:'ConstantI64',integer:String(rhs)},
      {id:1,type:'int',op:'ConstantI64',integer:String(lhs)},
      {id:2,type:'int',op:'CheckedDivide',left:1,right:0}
    ],term:{op:'return',value:2}}
  ]}];
  const audit=deriveScalarDivisionCandidates(doc,unit,digest);
  need(audit.candidates.length===1,'division inventory');
  const candidate=audit.candidates[0];
  const safe=rhs!==0n&&!(lhs===boundaries[0]&&rhs===-1n);
  need(candidate.model_result===(safe?'model_safe':'unknown'),'division verdict');
  need(candidate.function_id==='main/0'&&candidate.operation_id===2&&same(candidate.operand_ids,[1,0]),'division identity');
  need(candidate.runtime_check==='retain'&&audit.check_elision_authorized===false,'division overclaim');
  const sliced=traceScalarCfgValue(doc,unit,digest,'main',2);
  check(sliced,['v1','v0','v2'],[['v2','v1','operand',0],['v2','v0','operand',1]],['v1','v0']);
  need(sliced.nodes.find(n=>n.id==='v2').op==='checked_div','lost checked division opcode');
  need(sliced.nodes.find(n=>n.id==='v1').value===String(lhs)&&sliced.nodes.find(n=>n.id==='v0').value===String(rhs),'operand value mismatch');
  jointCases++;jointSafe+=Number(safe);
}
need(jointCases===25&&jointSafe===19,'incomplete division matrix');
console.log(JSON.stringify({jointCases,jointSafe,jointUnknown:jointCases-jointSafe}));

// Producer-label invariance of the consumer only: these are synthetic
// relabelled receipts, not independent compiler execution or parity proof.
const producerLabels=['atto-source.rs','atto-source.java','atto-source.llvm','atto-source.forge','atto-source.net','atto-source.cranelift','atto-source.js'];
let producerCases=0;
for(const producer of producerLabels){
  const sample=JSON.parse(JSON.stringify(cfg));
  sample.producer=producer;
  for(const id of [0,1,2,3]){
    const expected=traceScalarCfgValue(cfg,unit,digest,'select',id);
    const actual=traceScalarCfgValue(sample,unit,digest,'select',id);
    need(actual.declared_producer===producer,'producer provenance lost');
    need(same(actual,{...expected,declared_producer:producer}),'producer label changed semantic slice');
    need(!actual.producer_attested&&!actual.semantic_equivalence_proved&&!actual.g8_certified,'synthetic producer overclaim');
    producerCases++;
  }
}
need(producerCases===28,'producer matrix incomplete');
console.log(JSON.stringify({syntheticProducerCases:producerCases}));
