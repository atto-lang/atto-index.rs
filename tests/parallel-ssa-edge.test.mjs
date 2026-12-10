import {planParallelEdge,applyParallelEdge} from '../formal/parallel_ssa_edge.mjs';
const need=(ok,m)=>{if(!ok)throw Error(m)};
const C=(id,v)=>({id,type:'int',op:'ConstantI64',integer:String(v)});
const B=(id,params,ops,term)=>({id,params,ops,term});
const J=(target,args)=>({op:'jump',edge:{target,args}});
const params=[4,5,6,7].map(id=>({id,type:'int'}));
function fixture(args){
 return {schema:'atto-index-scalar-cfg-v1',producer:'synthetic',unit:'parallel.atto',source_sha256:'0'.repeat(64),scope:'normal-flow-scalar-ssa',functions:[
  {name:'main',ret:'int',entry:'entry',params:[],blocks:[
   B('entry',[],[C(0,0),C(1,1),C(2,2),C(3,3)],J('header',[0,1,2,3])),
   B('header',params.map(x=>({...x})),[{id:8,type:'bool',op:'ConstantBool',boolean:true}],{op:'branch',condition:8,yes:{target:'work',args:[]},no:{target:'exit',args:[]}}),
   B('work',[],[],J('header',args)),
   B('exit',[],[],{op:'return',value:4})
  ]}
 ]};
}
let cases=0,mutantDifferences=0;
const vectors=[[0n,1n,2n,3n],[-(1n<<63n),(1n<<63n)-1n,0n,-1n],[5n,5n,5n,5n],[0n,0n,1n,1n]];
for(let code=0;code<256;code++){
 const args=Array.from({length:4},(_,i)=>4+((code>>(2*i))&3)),d=fixture(args);
 for(const v of vectors){
  const full=new Map(v.map((x,i)=>[4+i,x])),input=new Map([...new Set(args)].map(id=>[id,full.get(id)]));
  const before=[...input],result=applyParallelEdge(d,'main','work','jump',input);
  need(result.plan.check_elision===false&&result.plan.evidence==='model_only','scope');
  need(result.bindings.size===4&&[...result.bindings].every(([id,value])=>value===v[args[id-4]-4]),'snapshot semantics');
  need(before.every(([id,value])=>input.get(id)===value)&&input.size===before.length,'input mutated');
  const mutant=new Map(full);for(let i=0;i<4;i++)mutant.set(i+4,mutant.get(args[i]));
  if([...result.bindings].some(([id,value])=>mutant.get(id)!==value))mutantDifferences++;
  cases++;
 }
}
const d=fixture([5,4,7,6]),values=new Map([[4,0n],[5,1n],[6,2n],[7,3n]]);
const controls=[
 ()=>applyParallelEdge(d,'main','work','yes',values),
 ()=>applyParallelEdge(d,'main','work','jump',new Map([[4,0n]])),
 ()=>applyParallelEdge(d,'main','work','jump',new Map([...values,[99,0n]])),
 ()=>applyParallelEdge(d,'main','work','jump',new Map([...values,[4,0]])),
 ()=>applyParallelEdge(d,'main','work','jump',new Map([...values,[4,1n<<63n]])),
 ()=>applyParallelEdge(d,'main','work','jump',new Map([...values,[4,-(1n<<63n)-1n]])),
 ()=>planParallelEdge(fixture([4,5,6]),'main','work','jump'),
 ()=>planParallelEdge(fixture([4,5,6,8]),'main','work','jump'),
 ()=>planParallelEdge(d,'absent','work','jump'),
 ()=>planParallelEdge(d,'main','absent','jump')
];
for(const f of controls){let failed=false;try{f()}catch{failed=true}need(failed,'bad edge admitted');}
need(planParallelEdge(d,'main','header','yes').target==='work','true edge');
need(planParallelEdge(d,'main','header','no').target==='exit','false edge');
need(cases===1024&&mutantDifferences>0,'inventory');
console.log('PARALLEL_SSA_EDGE_PASS cases='+cases+' rejections='+controls.length+' branch_controls=2 sequential_mutant_differences='+mutantDifferences+' MODEL_ONLY');
