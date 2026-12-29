import {verifySsaEvidence,compareSsaEvidence} from '../tools/ssa-evidence-v1.mjs';
const digest='a'.repeat(64),unit='src/μ.atto';
const c=(id,type,value)=>({id,type,op:'const',value});
const op=(id,type,kind,...args)=>({id,type,op:kind,args});
const phi=(id,type,...inputs)=>({id,type,inputs});
const i=(from,id)=>({from,id});
const ret=value=>({op:'return',value});
const jump=to=>({op:'jump',to});
const branch=(cond,yes,no)=>({op:'branch',cond,yes,no});
const b=(term,ops=[],phis=[])=>({phis,ops,term});
const fn=(id,params,result,blocks)=>({id,params,result,blocks});
const param=(id,type)=>({id,type});
const doc=functions=>({schema:'atto-ssa-evidence-v1',unit,source_sha256:digest,compiler:'atto-source.js',compiler_version:'test-v1',functions});
const diamond=doc([fn('main/1',[param('p','bool')],'int',[
  b(branch('p',1,2)),
  b(jump(3),[c('left','int','1')]),
  b(jump(3),[c('right','int','2')]),
  b(ret('join'),[],[phi('join','int',i(1,'left'),i(2,'right'))])
])]);
const loop=doc([fn('main/1',[param('p','bool')],'int',[
  b(jump(1),[c('init','int','0')]),
  b(branch('p',2,3),[],[phi('x','int',i(0,'init'),i(2,'next'))]),
  b(jump(1),[c('one','int','1'),op('next','int','add','x','one')]),
  b(ret('x'))
])]);
const call=doc([fn('identity/1',[param('p','int')],'int',[b(ret('p'))]),
  fn('main/0',[],'int',[b(ret('second'),[c('arg','int','42'),
    {id:'first',type:'int',op:'call',callee:'identity/1',args:['arg']},
    {id:'second',type:'int',op:'call',callee:'identity/1',args:['first']}])])]);
let checks=0,valid=0,invalid=0;
function expect(text,ok,u=unit,h=digest){
  let got=false,result;
  try{result=verifySsaEvidence(text,u,h);got=true;}catch(e){if(ok)throw e;}
  if(got!==ok)throw Error('unexpected admission: '+text.slice(0,250));
  checks++;if(ok)valid++;else invalid++;
  return result;
}
for(const d of [diamond,loop,call])expect(JSON.stringify(d),true);
const receipt=expect(JSON.stringify(call)+'\n',true);
if(receipt.calls!==2||receipt.producer_attested||receipt.semantic_equivalence_proved||receipt.g8_certified)throw Error('incorrect receipt claims');
function mutate(d,fn){let clone=JSON.parse(JSON.stringify(d));fn(clone.functions,clone);expect(JSON.stringify(clone),false);}
mutate(diamond,f=>f[0].blocks[3].term.value='left');
mutate(diamond,f=>f[0].blocks[3].phis[0].inputs[0].id='right');
mutate(diamond,f=>f[0].blocks[3].phis[0].inputs.pop());
mutate(diamond,f=>f[0].blocks[3].phis[0].inputs[1].from=1);
mutate(diamond,f=>f[0].blocks[3].phis[0].type='bool');
mutate(diamond,f=>f[0].blocks[0].term.cond='left');
mutate(diamond,f=>f[0].blocks[0].term.no=1);
mutate(diamond,f=>f[0].blocks[1].term.to=0);
mutate(diamond,f=>f[0].blocks[2].ops[0].id='left');
mutate(diamond,f=>f[0].blocks[2].ops[0].value='-0');
mutate(diamond,f=>f[0].blocks[2].ops[0].value='9223372036854775808');
mutate(diamond,f=>f[0].blocks[2].ops[0].value=1);
mutate(diamond,f=>f[0].blocks[2].ops[0].id='a\n');
mutate(diamond,f=>f[0].blocks[1].ops[0].op='unknown');
mutate(diamond,f=>f[0].blocks[3].term.value='missing');
mutate(diamond,f=>f[0].blocks[0].phis.push(phi('bad','bool')));
mutate(loop,f=>f[0].blocks[1].phis[0].inputs[0].id='next');
mutate(loop,f=>f[0].blocks[2].ops[1].args[0]='next');
mutate(loop,f=>f[0].blocks[2].ops[1].type='bool');
mutate(call,f=>f[1].blocks[0].ops[2].args=[]);
mutate(call,f=>f[1].blocks[0].ops[2].callee='unknown/1');
mutate(call,f=>f[1].blocks[0].ops[2].type='bool');
mutate(call,f=>f[1].blocks[0].ops[2].args=['second']);
mutate(call,f=>f[1].id='identity/1');
mutate(call,f=>f[1].id='main/1');
mutate(call,f=>f[0].params[0].type='bool');
mutate(call,f=>f[0].blocks[0].term.extra=true);
mutate(call,(f,d)=>d.compiler='atto-source.JS');
mutate(call,(f,d)=>d.compiler_version='');
mutate(call,(f,d)=>d.schema='other');
mutate(call,(f,d)=>d.source_sha256='b'.repeat(64));
mutate(call,(f,d)=>d.functions=[]);
const serialized=JSON.stringify(call);
expect(serialized.replace('"schema":','"schema":"discarded","schema":'),false);
expect(' '+serialized,false);
expect(serialized+'\n\n',false);
expect(serialized,false,'../x.atto');
expect(serialized,false,unit,'b'.repeat(64));
expect(' '.repeat(1048577),false);
// Exhaustive 1--4 block graphs with 0,1,2 successors, no entry edges;
// all block terminators are well typed. Independent reachability oracle.
let graphCases=0;
for(let n=1;n<=4;n++){
  const opts=[[]];
  for(let a=1;a<n;a++){opts.push([a]);for(let b=a+1;b<n;b++)opts.push([a,b]);}
  function enumerate(succ){
    if(succ.length<n){for(const s of opts)enumerate([...succ,s]);return;}
    const reachable=new Set(),work=[0];
    while(work.length){const v=work.pop();if(reachable.has(v))continue;reachable.add(v);work.push(...succ[v]);}
    const blocks=succ.map(s=>b(s.length===0?ret('p'):s.length===1?jump(s[0]):branch('p',...s)));
    expect(JSON.stringify(doc([fn('main/1',[param('p','bool')],'bool',blocks)])),reachable.size===n);
    graphCases++;
  }
  enumerate([]);
}
console.log(JSON.stringify({checks,valid,invalid,graphCases}));


// These are constructed interoperability fixtures, not native compiler receipts.
function compareFixture(a,b,expected,distinct=true){
  const r=compareSsaEvidence(JSON.stringify(a),JSON.stringify(b),unit,digest);
  if(r.equal!==expected||r.structural_candidate!==(expected&&distinct)||
    r.distinct_declared_producers!==distinct||r.producer_attested||r.semantic_equivalence_proved||r.g8_certified)
    throw Error('incorrect structural comparison');
  comparisons++;
}
let comparisons=0;
const clone=x=>JSON.parse(JSON.stringify(x));
function rename(doc,prefix){
  const d=clone(doc);
  d.compiler='atto-source.cranelift';
  for(const f of d.functions){
    const ref=id=>prefix+id;
    f.params.forEach(p=>p.id=ref(p.id));
    for(const b of f.blocks){
      for(const p of b.phis){p.id=ref(p.id);p.inputs.reverse();p.inputs.forEach(i=>i.id=ref(i.id));}
      for(const o of b.ops){o.id=ref(o.id);if(o.args)o.args=o.args.map(ref);}
      if(b.term.op==='return')b.term.value=ref(b.term.value);
      if(b.term.op==='branch')b.term.cond=ref(b.term.cond);
    }
  }
  d.functions.reverse();
  return d;
}
for(const d of [diamond,loop,call]){
  for(let n=0;n<64;n++)compareFixture(d,rename(d,'r'+n+'_'),true);
  compareFixture(d,d,true,false);
}
let changed=rename(call,'r_');
changed.functions.find(f=>f.id==='main/0').blocks[0].ops[0].value='43';
compareFixture(call,changed,false);
changed=rename(diamond,'r_');
[changed.functions[0].blocks[0].term.yes,changed.functions[0].blocks[0].term.no]=
  [changed.functions[0].blocks[0].term.no,changed.functions[0].blocks[0].term.yes];
compareFixture(diamond,changed,false);
changed=rename(call,'r_');
changed.functions.find(f=>f.id==='main/0').blocks[0].ops[2].args=['r_arg'];
compareFixture(call,changed,false);
changed=rename(call,'r_');
changed.source_sha256='b'.repeat(64);
let refused=false;
try{compareSsaEvidence(JSON.stringify(call),JSON.stringify(changed),unit,digest);}catch{refused=true;}
if(!refused)throw Error('source mismatch admitted');
comparisons++;
console.log(JSON.stringify({comparisons}));


// Edge-argument transposition reference tests for the verified .NET CFG
// producer. These fixtures are NOT receipts from an executed .NET binary.
let edgeCases=0,edgeAccepted=0;
const typed=['int','bool'];
for(const t0 of typed)for(const t1 of typed)
for(const p0 of [0,1])for(const p1 of [0,1])
for(const q0 of [0,1])for(const q1 of [0,1])
for(const reverse of [false,true]){
  const left=[p0,p1],right=[q0,q1];
  const paramTypes=[t0,t1];
  const edges=reverse?[[2,right],[1,left]]:[[1,left],[2,right]];
  const phis=paramTypes.map((t,i)=>phi('join'+i,t,...edges.map(([from,slots])=>({from,id:'p'+slots[i]}))));
  const d=doc([fn('main/3',[param('p0',t0),param('p1',t1),param('choose','bool')],t0,[
    b(branch('choose',1,2)),b(jump(3)),b(jump(3)),b(ret('join0'),[],phis)
  ])]);
  const oracle=left.every((s,i)=>paramTypes[s]===paramTypes[i])&&right.every((s,i)=>paramTypes[s]===paramTypes[i]);
  expect(JSON.stringify(d),oracle);
  edgeCases++;edgeAccepted+=Number(oracle);
}
let arithmeticCases=0;
for(const checked of ['checked_add','checked_sub','checked_mul']){
  const ordinary=checked.slice(8);
  const d=doc([fn('main/2',[param('a','int'),param('b','int')],'int',[b(ret('r'),[op('r','int',checked,'a','b')])])]);
  expect(JSON.stringify(d),true);
  const other=clone(d);other.compiler='atto-source.net';other.functions[0].blocks[0].ops[0].op=ordinary;
  compareFixture(d,other,false);
  mutate(d,f=>f[0].blocks[0].ops[0].type='bool');
  mutate(d,f=>f[0].blocks[0].ops[0].args=['a']);
  arithmeticCases+=4;
}
console.log(JSON.stringify({edgeCases,edgeAccepted,edgeRejected:edgeCases-edgeAccepted,arithmeticCases}));
